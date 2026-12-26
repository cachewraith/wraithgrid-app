//! Plugins that behave badly, run through `Plugins` as the window does. Each guest is a few
//! lines of WebAssembly text: what matters is what the app still does afterwards.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use wraithgrid_themes::{FetchFn, FetchResponse};

use super::*;

#[derive(Default)]
struct Seen(Mutex<Vec<(String, Out)>>);

impl Desk for Seen {
    fn said(&self, chat: &str, last: usize) -> Vec<Message> {
        let all = ["one", "two", "three"];
        (all[all.len() - last.min(3)..].iter())
            .map(|t| Message {
                role: "assistant",
                text: format!("{chat} {t}"),
                at: Some(1),
                tools: vec![],
            })
            .collect()
    }

    fn tell(&self, plugin: &str, out: Out) {
        self.0.lock().unwrap().push((plugin.into(), out));
    }
}

impl Seen {
    /// Waits for something the window is told, 10 s at most.
    fn wait<T>(&self, f: impl Fn(&Out) -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(t) = self.0.lock().unwrap().iter().find_map(|(_, o)| f(o)) {
                return t;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "never told: {:?}",
                self.0.lock().unwrap()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

/// A guest whose `wg_handle` is `body`; `call` sends the request at `$n` in `data` and leaves
/// the packed reply. Memory above 64 KB is handed out by `wg_alloc`.
fn guest(data: &[&str], body: &str) -> Vec<u8> {
    let mut segments = String::new();
    let mut funcs = String::new();
    for (i, d) in data.iter().enumerate() {
        let at = 1024 + i * 4096;
        let text: String = d.bytes().map(|b| format!("\\{b:02x}")).collect();
        segments.push_str(&format!("(data (i32.const {at}) \"{text}\")\n"));
        funcs.push_str(&format!(
            "(func $ask{i} (drop (call $call (i32.const {at}) (i32.const {}))))\n",
            d.len()
        ));
    }
    wat::parse_str(format!(
        r#"(module
          (import "wraithgrid_v1" "call" (func $call (param i32 i32) (result i64)))
          (memory (export "memory") 4)
          (global $top (mut i32) (i32.const 65536))
          {segments}
          {funcs}
          (func (export "wg_alloc") (param $n i32) (result i32) (local $p i32)
            (if (i32.gt_u (i32.add (global.get $top) (local.get $n)) (i32.const 262144))
              (then (global.set $top (i32.const 65536))))
            (local.set $p (global.get $top))
            (global.set $top (i32.add (global.get $top) (local.get $n)))
            (local.get $p))
          ;; Which message it is, by the 10th byte of {{"type":"x: s(tart) c(ommand) a(ction) e(vent) p(anel)
          (func $kind (param $p i32) (result i32) (i32.load8_u offset=9 (local.get $p)))
          (func $deep (param $n i32) (result i32)
            (i32.add (i32.const 1) (call $deep (i32.add (local.get $n) (i32.const 1)))))
          (func (export "wg_handle") (param $p i32) (param $n i32) (result i64)
            {body}
            (i64.const 0)))"#
    ))
    .unwrap()
}

/// `body` when the message starts with `kind`.
fn on(kind: char, body: &str) -> String {
    format!(
        "(if (i32.eq (call $kind (local.get $p)) (i32.const {})) (then {body}))",
        kind as u32
    )
}

struct Test {
    dir: tempfile::TempDir,
    seen: Arc<Seen>,
    plugins: Arc<Plugins>,
}

fn offline() -> FetchFn {
    Box::new(|_| anyhow::bail!("offline"))
}

impl Test {
    fn new() -> Test {
        Test::with(offline())
    }

    fn with(fetch: FetchFn) -> Test {
        let dir = tempfile::tempdir().unwrap();
        let seen = Arc::new(Seen::default());
        let plugins = Plugins::open(dir.path().join("plugins"), "2.20.0", seen.clone(), fetch);
        let t = Test { dir, seen, plugins };
        t.world();
        t
    }

    /// Two projects with a chat each; `account` is a place no plugin gets.
    fn world(&self) {
        let at = |p: &str| {
            let d = self.dir.path().join(p);
            fs::create_dir_all(&d).unwrap();
            d
        };
        fs::write(at("shop").join("a.txt"), "hello").unwrap();
        fs::write(at("shop").join(".env"), "KEY=1").unwrap();
        fs::write(at("other").join("b.txt"), "private").unwrap();
        let project = |id: &str| Project {
            id: id.into(),
            name: id.to_uppercase(),
            dir: Some(at(id)),
        };
        let chat = |id: &str, project: &str| Chat {
            id: id.into(),
            project: project.into(),
            title: format!("Title of {id}"),
            state: "idle",
        };
        self.plugins.set_world(World {
            app: "2.20.0".into(),
            language: "en".into(),
            dark: true,
            projects: vec![project("shop"), project("other")],
            chats: vec![chat("c1", "shop"), chat("c2", "other")],
            never: vec![at("account"), self.dir.path().join("plugins")],
            open: vec![],
        });
    }

    fn folder(&self, name: &str, manifest: &Value, wasm: &[u8]) -> PathBuf {
        let d = self.dir.path().join("code").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(FILE), manifest.to_string()).unwrap();
        fs::write(d.join(MODULE), wasm).unwrap();
        d
    }

    /// Installs from a folder with everything it asks for, for the project `shop`.
    fn install(&self, manifest: &Value, wasm: &[u8]) -> Result<(), String> {
        let d = self.folder(manifest["id"].as_str().unwrap(), manifest, wasm);
        let o = self.plugins.offer_folder(&d)?;
        self.plugins.accept(o, ["shop".to_string()].into())
    }

    fn state(&self, id: &str) -> Installed {
        let all = self.plugins.list();
        all.into_iter().find(|p| p.manifest.id == id).unwrap()
    }

    /// Runs the command `go` and gives back the panel's first text, the guest's way to say
    /// what it got.
    fn go(&self, id: &str) {
        assert!(self.plugins.command(id, "go"));
    }

    fn log_has(&self, id: &str, text: &str) -> String {
        let start = Instant::now();
        loop {
            let log = self.plugins.log(id);
            if log.contains(text) {
                return log;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{text} not in:\n{log}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn manifest(id: &str, more: Value) -> Value {
    let mut m = json!({ "id": id, "name": "Test", "author": "Tester", "version": "1.0.0",
        "api": "1.0", "commands": [{ "id": "go", "title": "Go" }], "panel": { "title": "Test" } });
    for (k, v) in more.as_object().unwrap() {
        m[k] = v.clone();
    }
    m
}

const NOTIFY: &str = r#"{"op":"notify","text":"alive"}"#;

fn alive(o: &Out) -> Option<()> {
    (*o == Out::Notify("alive".into())).then_some(())
}

#[test]
fn a_command_runs_and_the_state_is_kept() {
    let t = Test::new();
    let wasm = guest(&[NOTIFY], &on('c', "(call $ask0)"));
    t.install(&manifest("a", json!({})), &wasm).unwrap();
    assert!(t.state("a").running);
    t.go("a");
    t.seen.wait(alive);
    assert!(!t.plugins.command("a", "other") && !t.plugins.command("b", "go"));
    // The next start of the app.
    let again = Plugins::open(
        t.dir.path().join("plugins"),
        "2.20.0",
        t.seen.clone(),
        offline(),
    );
    assert!(!again.list()[0].running);
    again.start_all();
    assert!(again.list()[0].running && again.list()[0].problem.is_none());
    t.plugins.remove("a").unwrap();
    assert!(t.plugins.list().is_empty() && !t.dir.path().join("plugins/a").exists());
}

#[test]
fn modules_that_ask_for_more_are_refused() {
    let t = Test::new();
    let bad = |wat: &str| {
        t.install(&manifest("a", json!({})), &wat::parse_str(wat).unwrap())
            .unwrap_err()
    };
    let rest = r#"(memory (export "memory") 1)
        (func (export "wg_alloc") (param i32) (result i32) (i32.const 0))
        (func (export "wg_handle") (param i32 i32) (result i64) (i64.const 0))"#;
    let e = bad(&format!(
        r#"(module (import "wasi_snapshot_preview1" "fd_write" (func)) {rest})"#
    ));
    assert!(e.contains("wasi_snapshot_preview1.fd_write"), "{e}");
    bad(&format!(
        r#"(module (import "wraithgrid_v1" "call" (func (param i64))) {rest})"#
    ));
    bad(r#"(module (memory (export "memory") 1))"#);
    // A start function would run before anything watches it.
    let e = bad(&format!(
        "(module {rest} (func $s (loop $l (br $l))) (start $s))"
    ));
    assert!(!e.is_empty());
    bad(&format!("(module {rest} (memory 1))"));
    // More memory than there is for it.
    bad(r#"(module (memory (export "memory") 2000)
        (func (export "wg_alloc") (param i32) (result i32) (i32.const 0))
        (func (export "wg_handle") (param i32 i32) (result i64) (i64.const 0)))"#);
    assert!(t.install(&manifest("a", json!({})), b"MZ").is_err());
    assert!(t.plugins.list().is_empty());
    assert!(!t.dir.path().join("plugins/a").exists());
}

#[test]
fn a_loop_is_ended_and_three_turn_it_off() {
    let t = Test::new();
    let wasm = guest(&[], &on('c', "(loop $l (br $l))"));
    t.install(&manifest("a", json!({})), &wasm).unwrap();
    let start = Instant::now();
    t.go("a");
    let said = t.seen.wait(|o| match o {
        Out::Refused(s) => Some(s.clone()),
        _ => None,
    });
    assert!(said.contains("ran for too long"), "{said}");
    assert!(start.elapsed() < Duration::from_secs(4));
    // Its share of a minute (5 s) is gone after three: it isn't run again until there is room.
    t.go("a");
    t.go("a");
    let start = Instant::now();
    while t.state("a").enabled {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(20));
    }
    let s = t.state("a");
    assert!(!s.running && s.problem.unwrap().contains("3 crashes"));
}

#[test]
fn crashes_leave_the_app_and_the_next_message_alone() {
    let t = Test::new();
    // An action traps, a command says it is alive.
    for (i, bad) in [
        "(unreachable)",
        "(drop (i32.load (i32.const -4)))",
        "(return (i64.const -1))",
        "(drop (call $call (i32.const -8) (i32.const 100)))",
        "(drop (call $call (i32.const 0) (i32.const 0x7fffffff)))",
        "(drop (i32.div_u (i32.const 1) (i32.const 0)))",
    ]
    .iter()
    .enumerate()
    {
        let id = format!("a{i}");
        let wasm = guest(&[NOTIFY], &(on('a', bad) + &on('c', "(call $ask0)")));
        t.install(&manifest(&id, json!({})), &wasm).unwrap();
        t.seen.clear();
        assert!(t.plugins.action(&id, "x", Value::Null));
        t.seen.wait(|o| matches!(o, Out::Refused(_)).then_some(()));
        t.go(&id);
        t.seen.wait(alive);
        assert!(t.state(&id).running);
    }
}

#[test]
fn nesting_and_memory_have_an_end() {
    let t = Test::new();
    // `call` from inside `wg_alloc`: would nest without end.
    let nest = wat::parse_str(
        r#"(module
        (import "wraithgrid_v1" "call" (func $call (param i32 i32) (result i64)))
        (memory (export "memory") 1)
        (func (export "wg_alloc") (param i32) (result i32)
          (drop (call $call (i32.const 0) (i32.const 0))) (i32.const 8))
        (func (export "wg_handle") (param i32 i32) (result i64) (i64.const 0)))"#,
    )
    .unwrap();
    let e = t.install(&manifest("nest", json!({})), &nest).unwrap_err();
    assert!(e.contains("inside wg_alloc"), "{e}");
    // Memory past 64 MB isn't given; the guest lives on.
    let grow = guest(
        &[NOTIFY],
        &on(
            'c',
            "(if (i32.eq (memory.grow (i32.const 1100)) (i32.const -1)) (then (call $ask0)))",
        ),
    );
    t.install(&manifest("grow", json!({})), &grow).unwrap();
    t.go("grow");
    t.seen.wait(alive);
    // Endless recursion inside the guest.
    let deep = guest(
        &[NOTIFY],
        &(on('a', "(drop (call $deep (i32.const 1)))") + &on('c', "(call $ask0)")),
    );
    t.install(&manifest("deep", json!({})), &deep).unwrap();
    t.seen.clear();
    assert!(t.plugins.action("deep", "x", Value::Null));
    let said = t.seen.wait(|o| match o {
        Out::Refused(s) => Some(s.clone()),
        _ => None,
    });
    assert!(said.contains("nested too deep"), "{said}");
    t.go("deep");
    t.seen.wait(alive);
}

#[test]
fn nothing_is_given_that_was_not_agreed_to() {
    let t = Test::new();
    let ops = [
        r#"{"op":"chats.list"}"#,
        r#"{"op":"files.list","project":"x"}"#,
        r#"{"op":"net.fetch","url":"https://example.com/"}"#,
        r#"{"op":"accounts.list"}"#,
        r#"{"op":"draft","text":"x"}"#,
        r#"{"op":"open_link","url":"https://example.com/"}"#,
        r#"not json"#,
        r#"{"op":"panel.set","body":[{"kind":"html"}]}"#,
    ];
    let all: String = (0..ops.len()).map(|i| format!("(call $ask{i})")).collect();
    // On an event: nobody clicked.
    let wasm = guest(&ops, &on('e', &all));
    let m = manifest("a", json!({ "events": ["project.changed"] }));
    t.install(&m, &wasm).unwrap();
    t.plugins.event(&Happened {
        event: Event::ProjectChanged,
        chat: None,
        project: "shop".into(),
        at: 5,
    });
    let log = t.log_has("a", "panel.set");
    for line in [
        "[denied] chats.list",
        "[denied] files.list",
        "[denied] net.fetch: the user has not allowed example.com",
        "[unsupported] accounts.list",
        "[denied] draft",
        "[denied] open_link",
        "[invalid] ?",
        "[invalid] panel.set",
    ] {
        assert!(log.contains(line), "{line} not in\n{log}");
    }
    let told = t.seen.0.lock().unwrap();
    assert!(told.iter().all(|(_, o)| *o == Out::Changed), "{told:?}");
}

#[test]
fn a_permission_turned_off_works_at_once() {
    let t = Test::new();
    let wasm = guest(
        &[r#"{"op":"chats.list"}"#, NOTIFY],
        &on('c', "(call $ask0)(call $ask1)"),
    );
    let m = manifest("a", json!({ "permissions": [{ "kind": "chats.read" }] }));
    t.install(&m, &wasm).unwrap();
    t.go("a");
    t.seen.wait(alive);
    assert!(!t.plugins.log("a").contains("denied"));
    t.plugins.switch("a", &Permission::Chats, false).unwrap();
    t.go("a");
    t.log_has("a", "[denied] chats.list");
    assert!(t.state("a").running);
}

/// The broker's own answers, without a guest in between.
fn session(t: &Test, asks: Value) -> broker::Session {
    let m = manifest("a", json!({ "permissions": asks }));
    let m = Arc::new(Manifest::parse(m.to_string().as_bytes()).unwrap());
    let mut g = Grant::default();
    g.agree(&m.asks, ["shop".to_string()].into());
    let world = Arc::new(RwLock::new(t.plugins.world()));
    broker::Session::new(
        m,
        t.dir.path().join("data"),
        "salt".into(),
        Arc::new(RwLock::new(g)),
        world,
        t.seen.clone(),
    )
}

fn ask(s: &mut broker::Session, v: Value) -> Value {
    serde_json::from_slice(&s.answer(v.to_string().as_bytes()).0).unwrap()
}

#[test]
fn only_the_chosen_projects_are_read() {
    let t = Test::new();
    let mut s = session(
        &t,
        json!([{ "kind": "chats.read" }, { "kind": "files.read" }]),
    );
    let projects = ask(&mut s, json!({ "op": "projects.list" }));
    assert_eq!(projects["ok"].as_array().unwrap().len(), 1);
    let shop = projects["ok"][0]["id"].clone();
    // Its own name for it, never ours.
    assert_ne!(shop, "shop");
    let read = |s: &mut _, path: &str| {
        ask(
            s,
            json!({ "op": "files.read", "project": shop, "path": path }),
        )
    };
    assert_eq!(read(&mut s, "a.txt")["ok"]["body"], "hello");
    for bad in [".env", "../other/b.txt", "../plugins/state.json"] {
        assert_eq!(read(&mut s, bad)["error"]["code"], "not_found", "{bad}");
    }
    let list = ask(&mut s, json!({ "op": "files.list", "project": shop }));
    assert_eq!(
        list["ok"]["entries"],
        json!([{ "name": "a.txt", "folder": false }])
    );
    let chats = ask(&mut s, json!({ "op": "chats.list" }));
    let chats = chats["ok"].as_array().unwrap();
    assert_eq!(
        (chats.len(), &chats[0]["title"]),
        (1, &json!("Title of c1"))
    );
    let got = ask(
        &mut s,
        json!({ "op": "chats.read", "chat": chats[0]["id"], "last": 2 }),
    );
    assert_eq!(got["ok"]["messages"][1]["text"], "c1 three");
    // The other project's chat, by our id and by the name this plugin would have for it.
    for id in ["c2".to_string(), s.alias("chat", "c2"), "c1".into()] {
        let got = ask(&mut s, json!({ "op": "chats.read", "chat": id }));
        assert_eq!(got["error"]["code"], "not_found");
    }
}

#[test]
fn a_project_moved_into_an_account_is_not_read() {
    let t = Test::new();
    let mut s = session(&t, json!([{ "kind": "files.read" }]));
    let shop = s.alias("project", "shop");
    fs::write(t.dir.path().join("account/token"), "x").unwrap();
    s.world.write().unwrap().projects[0].dir = Some(t.dir.path().join("account"));
    let got = ask(
        &mut s,
        json!({ "op": "files.read", "project": shop, "path": "token" }),
    );
    assert_eq!(got["error"]["code"], "denied");
    // The folder that holds the accounts folder.
    s.world.write().unwrap().projects[0].dir = Some(t.dir.path().into());
    let got = ask(
        &mut s,
        json!({ "op": "files.read", "project": shop, "path": "account/token" }),
    );
    assert_eq!(got["error"]["code"], "denied");
}

#[test]
fn an_event_says_little_without_chats_read() {
    let t = Test::new();
    let h = |project: &str, chat: &str| Happened {
        event: Event::TurnFinished,
        chat: Some(chat.into()),
        project: project.into(),
        at: 7,
    };
    let s = session(&t, json!([]));
    let v = s.event(&h("shop", "c1"));
    let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["type", "event", "time", "chat"]);
    let s = session(&t, json!([{ "kind": "chats.read" }]));
    let v = s.event(&h("shop", "c1"));
    assert_eq!(
        (&v["title"], &v["text"]),
        (&json!("Title of c1"), &json!("c1 three"))
    );
    // A project that wasn't chosen.
    assert_eq!(s.event(&h("other", "c2")).get("title"), None);
}

#[test]
fn a_draft_needs_a_click_and_comes_once() {
    let t = Test::new();
    let mut s = session(&t, json!([]));
    let draft = json!({ "op": "draft", "text": "Hi\u{202e} there" });
    assert_eq!(ask(&mut s, draft.clone())["error"]["code"], "denied");
    s.click(Instant::now());
    assert_eq!(ask(&mut s, draft.clone())["ok"], Value::Null);
    assert_eq!(ask(&mut s, draft.clone())["error"]["code"], "denied");
    t.seen
        .wait(|o| (*o == Out::Draft("Hi there".into())).then_some(()));
    s.click(Instant::now() - Duration::from_secs(3));
    assert_eq!(ask(&mut s, draft)["error"]["code"], "denied");
    s.click(Instant::now());
    let link = |u: &str| json!({ "op": "open_link", "url": u });
    for bad in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "https://a:b@x.com/",
        "x",
    ] {
        assert_eq!(ask(&mut s, link(bad))["error"]["code"], "invalid", "{bad}");
    }
    assert_eq!(
        ask(&mut s, link("https://example.com/?q=1"))["ok"],
        Value::Null
    );
    t.seen
        .wait(|o| matches!(o, Out::OpenLink { known: false, .. }).then_some(()));
}

#[test]
fn too_many_requests_are_refused() {
    let t = Test::new();
    let mut s = session(&t, json!([]));
    for _ in 0..6 {
        assert_eq!(
            ask(&mut s, json!({ "op": "notify", "text": "x" }))["ok"],
            Value::Null
        );
    }
    let codes: BTreeSet<String> = (0..200)
        .map(|_| ask(&mut s, json!({ "op": "notify", "text": "x" }))["error"]["code"].to_string())
        .collect();
    assert_eq!(codes, ["\"too_often\"".to_string()].into());
    let big = json!({ "op": "log", "text": "x".repeat(300_000) });
    let mut s = session(&t, json!([]));
    assert_eq!(ask(&mut s, big)["error"]["code"], "too_large");
}

#[test]
fn a_local_plugin_with_permissions_waits_for_reload() {
    let t = Test::new();
    let wasm = |n: u32| {
        guest(
            &[NOTIFY],
            &(on('c', "(call $ask0)") + &format!("(drop (i32.const {n}))")),
        )
    };
    let later = |dir: &Path| {
        // Another time stamp, whatever the file system's step.
        let f = fs::File::options()
            .write(true)
            .open(dir.join(MODULE))
            .unwrap();
        f.set_modified(SystemTime::now() + Duration::from_secs(9))
            .unwrap();
    };
    let plain = manifest("plain", json!({}));
    let reads = manifest(
        "reads",
        json!({ "permissions": [{ "kind": "chats.read" }] }),
    );
    for m in [&plain, &reads] {
        t.install(m, &wasm(1)).unwrap();
    }
    t.plugins.look_at_folders();
    assert!(!t.state("plain").changed && !t.state("reads").changed);
    for m in [&plain, &reads] {
        let d = t.folder(m["id"].as_str().unwrap(), m, &wasm(2));
        later(&d);
    }
    t.plugins.look_at_folders();
    assert!(!t.state("plain").changed && t.state("reads").changed);
    // The next start doesn't run what nobody agreed to either.
    let again = Plugins::open(
        t.dir.path().join("plugins"),
        "2.20.0",
        t.seen.clone(),
        offline(),
    );
    again.start_all();
    let run: Vec<bool> = again.list().iter().map(|p| p.running).collect();
    assert_eq!(run, [true, false]);
    assert!(again.list()[1].problem.as_ref().unwrap().contains("Reload"));
    let o = t
        .plugins
        .offer_folder(&t.dir.path().join("code/reads"))
        .unwrap();
    assert!(o.agreed());
    let projects = o.projects.clone();
    t.plugins.accept(o, projects).unwrap();
    assert!(!t.state("reads").changed && t.state("reads").grant.in_project("shop"));
}

/// A GitHub of its own: what is at each address.
fn hub(files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>) -> FetchFn {
    Box::new(move |r| {
        let body = files.lock().unwrap().get(r.url).cloned();
        Ok(FetchResponse {
            status: if body.is_some() { 200 } else { 404 },
            content_length: None,
            body: body.unwrap_or_default(),
        })
    })
}

struct Hub {
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    entries: BTreeMap<String, Value>,
    blocked: Vec<Value>,
}

impl Hub {
    fn publish(&mut self, m: &Value, wasm: &[u8]) {
        let id = m["id"].as_str().unwrap().to_string();
        let v = m["version"].as_str().unwrap();
        let commit = catalog::sha256(format!("{id}{v}").as_bytes())[..40].to_string();
        let at = format!("https://raw.githubusercontent.com/octo/{id}/{commit}/");
        let m_text = m.to_string();
        let mut files = self.files.lock().unwrap();
        files.insert(format!("{at}{FILE}"), m_text.clone().into_bytes());
        files.insert(format!("{at}{MODULE}"), wasm.to_vec());
        drop(files);
        let entry = json!({ "id": id, "repo": format!("octo/{id}"), "commit": commit, "version": v,
            "files": { FILE: catalog::sha256(m_text.as_bytes()), MODULE: catalog::sha256(wasm) },
            "permissions": m.get("permissions").cloned().unwrap_or(json!([])) });
        self.entries.insert(id, entry);
        self.list();
    }

    fn list(&self) {
        let all: Vec<&Value> = self.entries.values().collect();
        let c = json!({ "format": 1, "plugins": all, "blocked": self.blocked });
        let mut files = self.files.lock().unwrap();
        files.insert(CATALOG_URL.into(), c.to_string().into_bytes());
    }
}

#[test]
fn a_catalog_plugin_is_pinned_updated_and_blocked() {
    let files = Arc::new(Mutex::new(BTreeMap::new()));
    let mut h = Hub {
        files: files.clone(),
        entries: BTreeMap::new(),
        blocked: vec![],
    };
    let t = Test::with(hub(files.clone()));
    let v = |v: &str, more: Value| {
        let mut m = manifest("a", more);
        m["version"] = json!(v);
        m
    };
    let wasm = guest(&[NOTIFY], &on('c', "(call $ask0)"));
    h.publish(&v("1.0.0", json!({})), &wasm);
    assert!(!t.plugins.uses_catalog());
    let c = t.plugins.catalog().unwrap();
    assert_eq!(t.plugins.listed(&c)[0].manifest.name, "Test");
    let o = t.plugins.offer_entry(&c.entries[0]).unwrap();
    assert!(o.new.is_empty() && !o.agreed());
    t.plugins.accept(o, BTreeSet::new()).unwrap();
    t.go("a");
    t.seen.wait(alive);
    assert!(t.plugins.uses_catalog() && t.plugins.updates(&c).is_empty());

    // An update that asks for more is asked about, and says that what it reads can leave.
    let asks = json!({ "permissions": [{ "kind": "chats.read" }, { "kind": "net", "hosts": ["api.example.com"] }] });
    h.publish(&v("1.10.0", asks), &wasm);
    let c = t.plugins.catalog().unwrap();
    let new = t.plugins.updates(&c);
    let o = t.plugins.offer_entry(&new[0]).unwrap();
    assert_eq!(o.updates.as_deref(), Some("1.0.0"));
    assert!(!o.agreed() && o.sends_away && o.new.len() == 2);
    // The one before runs until the user agrees.
    assert_eq!(t.state("a").manifest.version, "1.0.0");
    t.plugins
        .accept(o, ["shop".to_string(), "gone".into()].into())
        .unwrap();
    assert_eq!(t.state("a").grant.projects, ["shop".to_string()].into());
    let dir = t.dir.path().join("plugins/a");
    assert!(dir.join("1.10.0").exists() && !dir.join("1.0.0").exists());

    // A version that doesn't start leaves the one before.
    h.publish(
        &v("1.11.0", json!({})),
        &guest(&[], &on('s', "(unreachable)")),
    );
    let c = t.plugins.catalog().unwrap();
    let o = t.plugins.offer_entry(&c.entries[0]).unwrap();
    assert!(t
        .plugins
        .accept(o, BTreeSet::new())
        .unwrap_err()
        .contains("didn't start"));
    let s = t.state("a");
    assert!(s.running && s.manifest.version == "1.10.0" && s.grant.agreed.chats);
    assert!(!dir.join("1.11.0").exists());

    // Files that aren't the listed ones, there and here.
    let key = files
        .lock()
        .unwrap()
        .keys()
        .find(|k| k.contains(MODULE))
        .unwrap()
        .clone();
    let url = format!(
        "https://raw.githubusercontent.com/octo/a/{}/{MODULE}",
        c.entries[0].commit
    );
    assert!(key.contains("octo/a"));
    files.lock().unwrap().insert(url, b"\0asm other".to_vec());
    assert!(t
        .plugins
        .offer_entry(&c.entries[0])
        .err()
        .unwrap()
        .contains("not the file"));
    fs::write(dir.join("1.10.0").join(MODULE), b"\0asm other").unwrap();
    assert!(t
        .plugins
        .set_enabled("a", true)
        .unwrap_err()
        .contains("not the ones"));
    fs::write(dir.join("1.10.0").join(MODULE), &wasm).unwrap();
    t.plugins.set_enabled("a", true).unwrap();

    // Blocked: off now, and off at the next start without a connection.
    h.blocked =
        vec![json!({ "id": "a", "wasm": catalog::sha256(&wasm), "reason": "Sends chats away" })];
    h.list();
    t.plugins.catalog().unwrap();
    let s = t.state("a");
    assert!(!s.running && s.problem.unwrap().contains("Sends chats away"));
    assert!(t
        .plugins
        .set_enabled("a", true)
        .unwrap_err()
        .contains("Blocked"));
}

#[test]
fn the_same_id_from_elsewhere_starts_with_nothing() {
    let files = Arc::new(Mutex::new(BTreeMap::new()));
    let mut h = Hub {
        files: files.clone(),
        entries: BTreeMap::new(),
        blocked: vec![],
    };
    let t = Test::with(hub(files));
    let store = r#"{"op":"storage.set","key":"k","value":"mine"}"#;
    let asks = json!({ "permissions": [{ "kind": "chats.read" }] });
    let wasm = guest(&[store], &on('s', "(call $ask0)"));
    t.install(&manifest("a", asks.clone()), &wasm).unwrap();
    let kept = t.dir.path().join("plugins/a/data/storage.json");
    assert!(fs::read_to_string(&kept).unwrap().contains("mine"));
    h.publish(&manifest("a", asks), &guest(&[], "(unreachable)"));
    let c = t.plugins.catalog().unwrap();
    let o = t.plugins.offer_entry(&c.entries[0]).unwrap();
    assert!(o.replaces && o.updates.is_none() && o.new == [Permission::Chats]);
    // It fails: the first one is back with its data.
    assert!(t.plugins.accept(o, BTreeSet::new()).is_err());
    assert!(t.state("a").running && kept.exists());
    h.publish(&manifest("a", json!({})), &guest(&[NOTIFY], ""));
    let c = t.plugins.catalog().unwrap();
    let o = t.plugins.offer_entry(&c.entries[0]).unwrap();
    t.plugins.accept(o, BTreeSet::new()).unwrap();
    assert!(!kept.exists() && !t.state("a").grant.ever_read);
}

/// ADR 0007, section 5: nothing here can even name an account, a token or the relay.
#[test]
fn this_crate_knows_no_account() {
    let toml = include_str!("../Cargo.toml");
    let used = toml.lines().filter(|l| !l.trim_start().starts_with('#'));
    for l in used {
        for bad in ["cloud", "relay", "mods", "secrets", "usage"] {
            assert!(!l.starts_with(&format!("wraithgrid-{bad}")), "{l}");
        }
    }
}

/// The catalog's samples as they were built for interface 1.0: they have to run in every later
/// version of the app.
#[test]
fn the_samples_of_every_version_run() {
    let t = Test::new();
    let checklist: Value =
        serde_json::from_str(include_str!("../tests/samples/checklist.json")).unwrap();
    t.install(
        &checklist,
        include_bytes!("../tests/samples/checklist.wasm"),
    )
    .unwrap();
    let draft = |o: &Out| match o {
        Out::Draft(s) => Some(s.clone()),
        _ => None,
    };
    assert!(t.plugins.command("checklist", "before-done"));
    let s = t.seen.wait(draft);
    assert!(s.contains("Run the tests"), "{s}");
    t.seen.clear();
    t.plugins
        .set_setting("checklist", "tests", &json!(false))
        .unwrap();
    t.plugins
        .set_setting("checklist", "extra", &json!("Say hi."))
        .unwrap();
    t.plugins.command("checklist", "before-done");
    let s = t.seen.wait(draft);
    assert!(
        !s.contains("Run the tests") && s.ends_with("- [ ] Say hi."),
        "{s}"
    );

    let notes: Value = serde_json::from_str(include_str!("../tests/samples/notes.json")).unwrap();
    t.install(&notes, include_bytes!("../tests/samples/notes.wasm"))
        .unwrap();
    let rows = |o: &Out| match o {
        Out::Panel(p) => p.iter().find_map(|n| match n {
            Node::Row { label, .. } => Some(label.clone()),
            _ => None,
        }),
        _ => None,
    };
    t.plugins.panel_opened("notes");
    t.plugins.action("notes", "new-0", json!("Why two caches?"));
    assert_eq!(t.seen.wait(rows), "Why two caches?");
    // Kept through a restart.
    t.plugins.set_enabled("notes", false).unwrap();
    t.seen.clear();
    t.plugins.set_enabled("notes", true).unwrap();
    t.plugins.panel_opened("notes");
    assert_eq!(t.seen.wait(rows), "Why two caches?");
    t.plugins.action("notes", "ask-0", Value::Null);
    assert_eq!(t.seen.wait(draft), "Why two caches?");
    assert!(t.state("notes").problem.is_none());
}

/// The two samples from the real catalog, as a user installs them (#290). Needs the network:
/// CI runs it on every OS when it is started by hand, `cargo test -- --ignored` here.
#[test]
#[ignore = "reads the catalog on GitHub"]
fn the_samples_install_from_the_catalog() {
    let t = Test::with(Box::new(wraithgrid_themes::ureq_fetch));
    let c = t.plugins.catalog().unwrap();
    for id in ["checklist", "notes"] {
        let e = c.entries.iter().find(|e| e.id == id).unwrap();
        let o = t.plugins.offer_entry(e).unwrap();
        t.plugins.accept(o, BTreeSet::new()).unwrap();
    }
    // A palette command.
    assert!(t.plugins.command("checklist", "before-done"));
    let draft = t.seen.wait(|o| match o {
        Out::Draft(d) => Some(d.clone()),
        _ => None,
    });
    assert!(!draft.trim().is_empty());
    // A side panel.
    assert!(t.plugins.panel_opened("notes"));
    let nodes = t.seen.wait(|o| match o {
        Out::Panel(n) => Some(n.len()),
        _ => None,
    });
    assert!(nodes > 0);
}

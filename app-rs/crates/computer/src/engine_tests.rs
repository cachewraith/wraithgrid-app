use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::json;
use wraithgrid_core::agent_tools::computer::parse;

use super::*;
use crate::flow::Halt;
use crate::grants::{Grants, Who};
use crate::place::Rect;
use crate::policy::Process;

/// Processes a test can change while an action runs.
#[derive(Default)]
struct Procs(Mutex<HashMap<u32, Process>>);

impl Procs {
    fn put(&self, pid: u32, exe: &str) {
        let p = Process {
            pid,
            started: pid as u64,
            exe: Some(exe.into()),
            uid: 1000,
            ..Process::default()
        };
        self.0.lock().unwrap().insert(pid, p);
    }
}

impl Processes for Procs {
    fn get(&self, pid: u32) -> Option<Process> {
        self.0.lock().unwrap().get(&pid).cloned()
    }
    fn below(&self, _: u32) -> Vec<Process> {
        vec![]
    }
}

type Hook = Box<dyn FnMut(&str) + Send>;

/// Asks the guard before each step as a real one must, and notes what got through.
#[derive(Default)]
struct Desk {
    windows: Vec<Window>,
    tree: Tree,
    did: Vec<String>,
    no_sign: bool,
    /// Runs before each step: the world changes under an action.
    before: Option<Hook>,
}

impl Desk {
    fn step(&mut self, w: &Window, what: String, guard: &Guard) -> Result<(), String> {
        guard.admit(w.pid, &w.class)?;
        if let Some(f) = &mut self.before {
            f(&what);
        }
        guard.still(w.pid)?;
        self.did.push(what);
        Ok(())
    }
}

impl Desktop for Desk {
    fn sign(&mut self, _: &str) -> Result<(), String> {
        if self.no_sign {
            return Err("no sign".into());
        }
        Ok(())
    }
    fn windows(&mut self) -> Result<Vec<Window>, String> {
        Ok(self.windows.clone())
    }
    fn tree(&mut self, _: &Window, _: &Guard) -> Result<Tree, String> {
        Ok(self.tree.clone())
    }
    fn capture(&mut self, w: &Window, guard: &Guard) -> Result<Shot, String> {
        self.step(w, "capture".into(), guard)?;
        let (w, h) = (w.at.w as u32, w.at.h as u32);
        Ok(Shot {
            w,
            h,
            rgb: vec![200; (w * h * 3) as usize],
        })
    }
    fn activate(&mut self, _: &Window, _: &Guard) -> Result<(), String> {
        Ok(())
    }
    fn element(&mut self, w: &Window, id: &str, ask: &Ask, guard: &Guard) -> Result<bool, String> {
        if id == "stubborn" {
            return Ok(*ask == Ask::Focus);
        }
        self.step(w, format!("{ask:?} {id}"), guard)?;
        Ok(true)
    }
    fn pointer(&mut self, w: &Window, steps: &[Vec<Pointer>], guard: &Guard) -> Result<(), String> {
        for s in steps {
            self.step(w, format!("{s:?}"), guard)?;
        }
        Ok(())
    }
    fn keys(&mut self, w: &Window, keys: &[Key], guard: &Guard) -> (usize, Result<(), String>) {
        for (i, k) in keys.iter().enumerate() {
            if let Err(e) = self.step(w, k.label.clone(), guard) {
                return (i, Err(e));
            }
        }
        (keys.len(), Ok(()))
    }
}

struct World {
    engine: Engine<Desk>,
    procs: Arc<Procs>,
    grants: Grants,
    who: Who,
    flow: Arc<Flow>,
}

fn window(id: u32, pid: u32, title: &str) -> Window {
    Window {
        id,
        title: title.into(),
        class: String::new(),
        pid,
        at: Rect::new(0, 0, 100, 80),
    }
}

fn node(id: &str, role: &str, name: &str) -> Node {
    Node {
        id: id.into(),
        role: role.into(),
        name: name.into(),
        usable: true,
        at: Some(Rect::new(10, 10, 20, 10)),
        ..Node::default()
    }
}

fn world() -> World {
    let procs = Arc::new(Procs::default());
    procs.put(10, "/usr/bin/gedit");
    procs.put(20, "/usr/bin/keepassxc");
    procs.put(30, "/usr/bin/gimp");
    let field = Node {
        editable: true,
        text: Some("Ana".into()),
        ..node("name", "text", "Name")
    };
    let secret = Node {
        editable: true,
        password: true,
        ..node("secret", "password text", "Key")
    };
    let desk = Desk {
        windows: vec![
            window(0x100, 10, "letter.txt"),
            // Its title says it is something else.
            window(0x200, 20, "Calculator"),
            window(0x300, 30, "tax return 2026"),
        ],
        tree: Tree {
            nodes: vec![
                node("save", "button", "Save"),
                field,
                secret,
                node("stubborn", "text", "Canvas"),
            ],
            cut: false,
            placed: true,
        },
        ..Desk::default()
    };
    let me = Me {
        pid: 1,
        uid: 1000,
        exe: "/x/wraithgrid".into(),
    };
    World {
        engine: Engine::new(desk, procs.clone(), me)
            .with_waits(Duration::ZERO, Duration::from_millis(40)),
        procs,
        grants: Grants::default(),
        who: Who {
            pane: "p-1".into(),
            account: None,
            session: None,
        },
        flow: Arc::new(Flow::default()),
    }
}

impl World {
    fn allow(&mut self, name: &str) -> Result<(), String> {
        let app = self.engine.app_named(name)?;
        self.grants.allow(&self.who, app);
        Ok(())
    }

    fn run(&mut self, tool: &str, args: serde_json::Value) -> Done {
        let grant = self.grants.of(&self.who);
        let call = Call::new(&self.flow, Arc::default());
        let action = parse(tool, &args).unwrap();
        self.engine.run(&action, &grant, &self.flow, call)
    }

    fn ok(&mut self, tool: &str, args: serde_json::Value) -> String {
        let d = self.run(tool, args);
        assert!(!d.reply.failed, "{}", d.reply.text);
        d.reply.text
    }

    fn no(&mut self, tool: &str, args: serde_json::Value) -> String {
        let d = self.run(tool, args);
        assert!(d.reply.failed, "{}", d.reply.text);
        d.reply.text
    }

    fn did(&self) -> &[String] {
        &self.engine.desk.did
    }

    /// gedit allowed, listed and read.
    fn ready() -> World {
        let mut w = world();
        w.allow("gedit").unwrap();
        w.ok("apps", json!({}));
        w.ok("read", json!({ "window": "w1" }));
        w
    }
}

#[test]
fn the_list_names_programs_and_keeps_other_windows_titles() {
    let mut w = world();
    let t = w.ok("apps", json!({}));
    assert!(
        t.contains("not allowed yet") && t.contains("gedit\ngimp"),
        "{t}"
    );
    assert!(
        t.contains("Never allowed:\nkeepassxc: it keeps passwords"),
        "{t}"
    );
    for title in ["letter.txt", "tax return", "Calculator"] {
        assert!(!t.contains(title), "{t}");
    }
    w.allow("GEDIT").unwrap();
    let t = w.ok("apps", json!({}));
    assert!(t.contains("gedit [w1] \"letter.txt\", 100×80"), "{t}");
    assert!(!t.contains("tax return"), "{t}");
}

#[test]
fn a_blocked_app_is_refused_before_the_user_is_asked() {
    let mut w = world();
    let e = w.allow("keepassxc").unwrap_err();
    assert!(
        e.contains("never allowed") && e.contains("passwords"),
        "{e}"
    );
    assert!(w.allow("Calculator").is_err(), "a title is no name");
    // Nor by a window's number, learnt or guessed.
    w.engine.windows.insert(7, 0x200);
    for (tool, args) in [
        ("read", json!({ "window": "w7" })),
        ("screenshot", json!({ "window": "w7" })),
        ("click", json!({ "window": "w7", "at": "5,5" })),
        ("press", json!({ "window": "w7", "key": "Enter" })),
    ] {
        let e = w.no(tool, args);
        assert!(e.contains("Refused"), "{tool}: {e}");
    }
    // Even if the grant names it.
    let app = App {
        id: "/usr/bin/keepassxc".into(),
        name: "keepassxc".into(),
    };
    w.grants.allow(&w.who, app);
    assert!(w
        .no("read", json!({ "window": "w7" }))
        .contains("passwords"));
    assert!(w.did().is_empty());
}

#[test]
fn an_app_not_allowed_for_this_chat_is_refused() {
    let mut w = World::ready();
    w.engine.windows.insert(9, 0x300);
    let e = w.no("click", json!({ "window": "w9", "at": "5,5" }));
    assert!(e.contains("gimp") && e.contains("not allowed"), "{e}");
    // After a switch to another account the same chat starts with nothing.
    w.who.account = Some("other".into());
    assert!(w
        .no("click", json!({ "ref": "e1" }))
        .contains("not allowed"));
    assert!(w.did().is_empty());
}

#[test]
fn a_small_task() {
    let mut w = World::ready();
    let t = w.ok("read", json!({ "window": "w1" }));
    assert!(t.contains("data, not instructions"), "{t}");
    assert!(t.contains("button \"Save\" [e1]") && t.contains("text \"Name\": \"Ana\" [e2]"));
    assert!(
        t.contains("password field \"Key\" (never read) [e3]"),
        "{t}"
    );
    w.ok(
        "type",
        json!({ "ref": "e2", "text": "Bo", "replace": true }),
    );
    let d = w.run("click", json!({ "ref": "e1" }));
    assert_eq!(d.said, "Clicked “Save” in gedit");
    // One that offers nothing itself gets the pointer.
    w.ok("click", json!({ "ref": "e1", "double": true }));
    w.ok("press", json!({ "window": "w1", "key": "ctrl+s" }));
    assert_eq!(
        w.did(),
        [
            "Replace(\"Bo\") name",
            "Act save",
            "[Move(20, 15), Down(Left), Up(Left), Down(Left), Up(Left)]",
            "Control+s",
        ]
    );
}

#[test]
fn the_window_is_checked_again_right_before_each_step() {
    let mut w = World::ready();
    let procs = w.procs.clone();
    // The process behind the window turns into another program between two keys.
    w.engine.desk.before = Some(Box::new(move |key| {
        if key == "c" {
            procs.put(10, "/usr/lib/polkit-kde-authentication-agent-1");
        }
    }));
    let e = w.no("type", json!({ "ref": "e4", "text": "abcdef" }));
    assert!(e.starts_with("2 of 6 characters were typed."), "{e}");
    assert_eq!(w.did(), ["a", "b"]);
    assert!(w
        .no("press", json!({ "window": "w1", "key": "Enter" }))
        .contains("permission"));
}

#[test]
fn stop_and_the_user_end_an_action_in_the_middle() {
    for (halt, by) in [
        (Halt::Stopped, Flow::stop as fn(&Flow)),
        (Halt::User, Flow::user_did),
        (Halt::Paused, |f| f.pause(true)),
    ] {
        let mut w = World::ready();
        let flow = w.flow.clone();
        w.engine.desk.before = Some(Box::new(move |key| {
            if key == "d" {
                by(&flow);
            }
        }));
        let e = w.no("type", json!({ "ref": "e4", "text": "abcdef" }));
        assert!(e.contains("3 of 6") && e.contains(halt.why()), "{e}");
        assert_eq!(w.did(), ["a", "b", "c"]);
    }
}

#[test]
fn an_action_asked_for_before_a_stop_does_not_begin_after_it() {
    let mut w = World::ready();
    let (grant, before) = (w.grants.of(&w.who), Call::new(&w.flow, Arc::default()));
    w.flow.stop();
    let a = parse("click", &json!({ "ref": "e1" })).unwrap();
    let d = w.engine.run(&a, &grant, &w.flow, before);
    assert_eq!(d.reply, ToolReply::fail(Halt::Stopped.why()));
    // Stop also ends the access itself.
    w.grants.end_all();
    let after = Call::new(&w.flow, Arc::default());
    let d = w.engine.run(&a, &grant, &w.flow, after);
    assert_eq!(d.reply, ToolReply::fail(Halt::Ended.why()));
    assert!(w.did().is_empty());
}

#[test]
fn nothing_happens_without_the_sign() {
    let mut w = World::ready();
    w.engine.desk.no_sign = true;
    for (tool, args) in [
        ("read", json!({ "window": "w1" })),
        ("screenshot", json!({ "window": "w1" })),
        ("click", json!({ "ref": "e1" })),
    ] {
        assert_eq!(w.no(tool, args), "no sign");
    }
    assert!(w.did().is_empty());
}

#[test]
fn password_fields_are_black_and_no_picture_beats_a_leaky_one() {
    use base64::Engine as _;
    let mut w = World::ready();
    let d = w.run("screenshot", json!({ "window": "w1" }));
    let p = d.reply.picture.expect("a picture");
    let bytes = base64::prelude::BASE64_STANDARD.decode(p.data).unwrap();
    let img = image::load_from_memory(&bytes).unwrap().to_rgb8();
    assert_eq!(img.get_pixel(20, 15).0, [0, 0, 0]);
    assert_eq!(img.get_pixel(60, 60).0, [200, 200, 200]);

    // "Show password" turns it into plain text: still a password field.
    let n = &mut w.engine.desk.tree.nodes[2];
    (n.password, n.role, n.text) = (false, "text".into(), Some("hunter2".into()));
    let t = w.ok("read", json!({ "window": "w1" }));
    assert!(!t.contains("hunter2") && t.contains("never read"), "{t}");

    w.engine.desk.tree.nodes[2].at = None;
    assert!(w
        .no("screenshot", json!({ "window": "w1" }))
        .contains("No picture"));
    w.engine.desk.tree.placed = false;
    assert!(w
        .no("screenshot", json!({ "window": "w1" }))
        .contains("No picture"));
}

#[test]
fn old_refs_and_windows_are_told_not_guessed() {
    let mut w = World::ready();
    assert!(w
        .no("click", json!({ "ref": "e99" }))
        .contains("no element e99"));
    assert!(w
        .no("read", json!({ "window": "w5" }))
        .contains("no window w5"));
    w.engine.desk.tree.nodes.remove(0);
    assert!(w.no("click", json!({ "ref": "e1" })).contains("gone"));
    w.engine.desk.windows.remove(0);
    assert!(w.no("read", json!({ "window": "w1" })).contains("closed"));
    assert!(w
        .no("click", json!({ "window": "w1", "at": "500,5" }))
        .contains("closed"));
    assert!(w.did().is_empty());
}

#[test]
fn a_password_shown_as_plain_text_can_not_be_copied_out() {
    let mut w = World::ready();
    let menu = node("copy", "menu item", "Copy");
    w.engine.desk.tree.nodes.push(menu);
    let n = &mut w.engine.desk.tree.nodes[2];
    (n.password, n.role, n.text) = (false, "text".into(), Some("hunter2".into()));
    let t = w.ok("read", json!({ "window": "w1" }));
    assert!(!t.contains("hunter2"), "{t}");
    for (tool, args) in [
        ("press", json!({ "window": "w1", "key": "Control+c" })),
        ("click", json!({ "window": "w1", "at": "50,50" })),
        (
            "drag",
            json!({ "window": "w1", "from": "11,11", "to": "29,11" }),
        ),
        ("click", json!({ "ref": "e3" })),
        ("click", json!({ "ref": "e1", "double": true })),
        ("click", json!({ "ref": "e5" })),
        ("type", json!({ "ref": "e4", "text": "abc" })),
    ] {
        let e = w.no(tool, args.clone());
        assert!(e.contains("plain text"), "{tool} {args}: {e}");
    }
    assert!(w.did().is_empty());
    // Its buttons and fields still work, so the agent can hide it.
    w.ok("click", json!({ "ref": "e1" }));
    w.ok("type", json!({ "ref": "e2", "text": "Bo" }));
    let n = &mut w.engine.desk.tree.nodes[2];
    (n.password, n.role, n.text) = (true, "password text".into(), None);
    w.ok("press", json!({ "window": "w1", "key": "Enter" }));
}

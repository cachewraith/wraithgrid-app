//! Computer use on a real X server (#289): an Xvfb of the test's own, with its own D-Bus session
//! and a small GTK app (`tests/fixtures/computer-form.py`). It never touches the display or bus
//! of whoever runs it: `Box::start` refuses to go on unless both are its own. Skipped where Xvfb,
//! dbus-daemon, at-spi2-core or GTK for Python isn't installed.
#![cfg(target_os = "linux")]

use std::io::{BufRead as _, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use wraithgrid_computer::engine::{Done, Engine};
use wraithgrid_computer::flow::{Call, Flow};
use wraithgrid_computer::grants::{Grants, Who};
use wraithgrid_computer::linux::{self, procs, Place, X11};
use wraithgrid_computer::Painted;
use wraithgrid_core::agent_tools::computer::parse;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// A display and a session bus of the test's own, ended with it.
struct Private {
    dir: PathBuf,
    xvfb: Child,
    bus: Child,
    place: Place,
    display: String,
}

fn first_line(c: &mut Child) -> Option<String> {
    let mut line = String::new();
    BufReader::new(c.stdout.take()?).read_line(&mut line).ok()?;
    let line = line.trim().to_string();
    (!line.is_empty()).then_some(line)
}

/// Displays people use: refused whatever else is true.
const NEVER: &[&str] = &[":0", ":1"];

/// The Xvfb behind `display`, when it is one that our own `xvfb-run` started.
fn own_server(display: &str, runner: u32) -> Option<u32> {
    if NEVER.contains(&display) {
        return None;
    }
    let lock = format!("/tmp/.X{}-lock", display.strip_prefix(':')?);
    let pid: u32 = std::fs::read_to_string(lock).ok()?.trim().parse().ok()?;
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let parent = stat[stat.rfind(')')? + 1..].split_whitespace().nth(1)?;
    (exe.file_name()? == "Xvfb" && parent == runner.to_string()).then_some(pid)
}

/// A display from `xvfb-run -a`, which leaves numbers in use alone (`Xvfb -displayfd` does not:
/// it takes over the socket of a running Xwayland). It ends when its stdin is closed.
fn xvfb() -> Option<(Child, String)> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut c = Command::new("xvfb-run")
        .args(["-a", "-s", "-screen 0 1000x800x24 -nolisten tcp -ac"])
        .args(["sh", "-c", "echo $DISPLAY; exec cat"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()
        .or_else(|| skip("xvfb-run"))?;
    let display = first_line(&mut c).expect("xvfb-run gives a display");
    Some((c, display))
}

/// Ends a program of ours: by closing its stdin where that is enough, so it tidies up.
fn end(c: &mut Child) {
    if c.stdin.take().is_none() {
        let _ = Command::new("kill").arg(c.id().to_string()).status();
    }
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if !matches!(c.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = c.kill();
    let _ = c.wait();
}

impl Private {
    fn start() -> Option<Private> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let gtk = Command::new("python3")
            .args([
                "-c",
                "import gi; gi.require_version('Gtk', '3.0'); gi.require_version('Atspi', '2.0')",
            ])
            .stderr(Stdio::null())
            .status();
        if !gtk.is_ok_and(|s| s.success()) {
            return skip("GTK 3 for Python");
        }
        if !std::path::Path::new("/usr/share/dbus-1/services/org.a11y.Bus.service").exists() {
            return skip("at-spi2-core");
        }
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("wgc-{}-{n}", std::process::id()));
        for d in ["run", "home"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        use std::os::unix::fs::PermissionsExt as _;
        let private = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(dir.join("run"), private).unwrap();
        let (xvfb, display) = xvfb()?;
        let mut bus = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .env_clear()
            .envs(env(&dir, &display))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .or_else(|| skip("dbus-daemon"))?;
        let address = first_line(&mut bus).expect("dbus-daemon says its address");
        let p = Private {
            place: Place {
                display: Some(display.clone()),
                session_bus: Some(address),
            },
            dir,
            xvfb,
            bus,
            display,
        };
        p.assert_own();
        Some(p)
    }

    /// Nothing below may reach the display or the session of whoever runs the tests.
    fn assert_own(&self) {
        let server = own_server(&self.display, self.xvfb.id());
        assert!(server.is_some(), "{} is not our Xvfb", self.display);
        assert_ne!(std::env::var("DISPLAY").ok(), Some(self.display.clone()));
        let bus = self.place.session_bus.clone();
        assert!(bus.is_some() && std::env::var("DBUS_SESSION_BUS_ADDRESS").ok() != bus);
    }

    /// The accessibility bus is the one in our own folder, not the desktop's.
    fn assert_own_elements(&self) {
        let bus = self.place.session_bus.clone().unwrap();
        let bus = zbus::blocking::connection::Builder::address(bus.as_str())
            .and_then(|b| b.build())
            .unwrap();
        let name = Some("org.a11y.Bus");
        let m = bus.call_method(name, "/org/a11y/bus", name, "GetAddress", &());
        let address: String = m.unwrap().body().deserialize().unwrap();
        let ours = self.dir.to_string_lossy().into_owned();
        assert!(address.contains(&ours), "not our bus: {address}");
    }

    fn app(&self, args: &[&str]) -> Form {
        let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/fixtures/computer-form.py");
        self.run(file, args)
    }

    fn run(&self, file: PathBuf, args: &[&str]) -> Form {
        self.assert_own();
        let mut child = Command::new("python3")
            .arg(file)
            .args(args)
            .env_clear()
            .envs(env(&self.dir, &self.display))
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                self.place.session_bus.clone().unwrap(),
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let (tx, rx) = channel();
        let out = BufReader::new(child.stdout.take().unwrap());
        std::thread::spawn(move || {
            for l in out.lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        let form = Form { child, said: rx };
        assert_eq!(form.next(), "ready");
        form
    }

    /// Another program on this display.
    fn other(&self) -> (RustConnection, u32) {
        self.assert_own();
        let (c, s) = x11rb::connect(Some(&self.display)).unwrap();
        let root = c.setup().roots[s].root;
        (c, root)
    }
}

fn env(dir: &std::path::Path, display: &str) -> Vec<(String, String)> {
    let d = |s: &str| dir.join(s).to_string_lossy().into_owned();
    [
        ("PATH", "/usr/local/bin:/usr/bin:/bin".to_string()),
        ("HOME", d("home")),
        ("XDG_RUNTIME_DIR", d("run")),
        ("XDG_SESSION_TYPE", "x11".into()),
        ("GDK_BACKEND", "x11".into()),
        ("LANG", "C.UTF-8".into()),
        ("GTK_THEME", "Adwaita".into()),
        ("DISPLAY", display.into()),
        // The other one wants a systemd session.
        ("ATSPI_DBUS_IMPLEMENTATION", "dbus-daemon".into()),
    ]
    .map(|(k, v)| (k.to_string(), v))
    .to_vec()
}

fn skip<T>(what: &str) -> Option<T> {
    eprintln!("skipped: {what} is not installed");
    None
}

impl Drop for Private {
    fn drop(&mut self) {
        for c in [&mut self.bus, &mut self.xvfb] {
            end(c);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Form {
    child: Child,
    said: Receiver<String>,
}

impl Form {
    fn next(&self) -> String {
        self.said
            .recv_timeout(Duration::from_secs(20))
            .expect("the app says something")
    }

    fn quiet(&self) {
        let r = self.said.recv_timeout(Duration::from_millis(400));
        assert!(r.is_err(), "the app got input: {r:?}");
    }
}

impl Drop for Form {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Agent {
    engine: Engine<X11>,
    flow: Arc<Flow>,
    grants: Grants,
    who: Who,
    stops_heard: Arc<AtomicUsize>,
}

fn agent(p: &Private) -> Agent {
    p.assert_own();
    p.assert_own_elements();
    let (flow, heard) = (Arc::new(Flow::default()), Arc::new(AtomicUsize::new(0)));
    let h = heard.clone();
    let sign = |_: &str, _: f64| {
        Some(Painted {
            w: 300,
            h: 24,
            bgrx: vec![0xcc; 300 * 24 * 4],
        })
    };
    let desk = linux::open(&p.place, flow.clone(), Arc::new(sign), move || {
        h.fetch_add(1, Ordering::SeqCst);
    })
    .unwrap();
    Agent {
        engine: Engine::new(desk, Arc::new(procs::Procs), procs::me())
            .with_waits(Duration::from_millis(300), Duration::from_secs(5)),
        flow,
        grants: Grants::default(),
        who: Who {
            pane: "p-1".into(),
            account: None,
            session: None,
        },
        stops_heard: heard,
    }
}

impl Agent {
    fn run(&mut self, tool: &str, args: serde_json::Value) -> Done {
        let grant = self.grants.of(&self.who);
        let call = Call::new(&self.flow, Arc::default());
        let a = parse(tool, &args).unwrap();
        self.engine.run(&a, &grant, &self.flow, call)
    }

    fn ok(&mut self, tool: &str, args: serde_json::Value) -> String {
        let d = self.run(tool, args.clone());
        assert!(!d.reply.failed, "{tool} {args}: {}", d.reply.text);
        d.reply.text
    }

    fn no(&mut self, tool: &str, args: serde_json::Value) -> String {
        let d = self.run(tool, args.clone());
        assert!(d.reply.failed, "{tool} {args}: {}", d.reply.text);
        d.reply.text
    }

    fn allow(&mut self, name: &str) {
        let until = Instant::now() + Duration::from_secs(5);
        let app = loop {
            match self.engine.app_named(name) {
                Ok(a) => break a,
                Err(e) => assert!(Instant::now() < until, "{e}"),
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        self.grants.allow(&self.who, app);
    }
}

/// The ref on the line that has `what`.
fn at(text: &str, what: &str) -> String {
    let line = text.lines().find(|l| l.contains(what) && l.contains("[e"));
    let line = line.unwrap_or_else(|| panic!("no {what} in\n{text}"));
    let from = line.find("[e").expect("a ref") + 1;
    line[from..].split(']').next().unwrap().into()
}

fn picture(d: &Done) -> image::RgbImage {
    use base64::Engine as _;
    let p = d
        .reply
        .picture
        .as_ref()
        .unwrap_or_else(|| panic!("{}", d.reply.text));
    let bytes = base64::prelude::BASE64_STANDARD.decode(&p.data).unwrap();
    image::load_from_memory(&bytes).unwrap().to_rgb8()
}

/// Sends keys as another program would: Control, Alt and Escape is the user's stop here.
fn press_stop(c: &RustConnection, root: u32) {
    let (min, max) = (c.setup().min_keycode, c.setup().max_keycode);
    let map = c
        .get_keyboard_mapping(min, max - min + 1)
        .unwrap()
        .reply()
        .unwrap();
    let per = map.keysyms_per_keycode as usize;
    let code = |sym: u32| {
        let i = map
            .keysyms
            .chunks(per)
            .position(|k| k.contains(&sym))
            .unwrap();
        min + i as u8
    };
    let keys = [code(0xffe3), code(0xffe9), code(0xff1b)];
    for k in keys {
        c.xtest_fake_input(2, k, 0, root, 0, 0, 0).unwrap();
    }
    for k in keys.iter().rev() {
        c.xtest_fake_input(3, *k, 0, root, 0, 0, 0).unwrap();
    }
    c.sync().unwrap();
}

/// Everything the tests below start, and no input or picture: the displays people use stay as
/// they were, and nothing is left behind.
#[test]
fn the_display_is_our_own_and_leaves_nothing_behind() {
    let sockets = || -> Vec<(String, u64)> {
        use std::os::unix::fs::MetadataExt as _;
        let all = std::fs::read_dir("/tmp/.X11-unix")
            .into_iter()
            .flatten()
            .flatten();
        let mut v: Vec<_> = all
            .filter_map(|e| Some((e.file_name().into_string().ok()?, e.metadata().ok()?.ino())))
            .filter(|(n, _)| n.starts_with("X0") || n == "X1" || n.starts_with("X1_"))
            .collect();
        v.sort();
        v
    };
    let before = sockets();
    for real in NEVER {
        assert_eq!(own_server(real, std::process::id()), None);
    }
    let Some(p) = Private::start() else { return };
    let _form = p.app(&[]);
    p.assert_own_elements();
    let socket = PathBuf::from(format!("/tmp/.X11-unix/X{}", &p.display[1..]));
    // By inode: a test beside this one may take the number as soon as it is free.
    let ino = || {
        use std::os::unix::fs::MetadataExt as _;
        std::fs::symlink_metadata(&socket).ok().map(|m| m.ino())
    };
    let ours = ino();
    assert!(ours.is_some());
    drop(_form);
    drop(p);
    // `xvfb-run` may return just before its server has tidied up.
    let until = Instant::now() + Duration::from_secs(10);
    while ino() == ours && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_ne!(ino(), ours, "our socket is left behind");
    assert_eq!(sockets(), before);
}

#[test]
fn an_agent_finishes_a_small_task_in_an_allowed_app() {
    let Some(p) = Private::start() else { return };
    let form = p.app(&[]);
    let mut a = agent(&p);

    let t = a.ok("apps", json!({}));
    assert!(
        t.contains("not allowed yet") && t.contains("computer-form"),
        "{t}"
    );
    assert!(
        !t.contains("Order form"),
        "a title before it is allowed: {t}"
    );
    a.allow("computer-form");
    let t = a.ok("apps", json!({}));
    assert!(t.contains("[w1] \"Order form\""), "{t}");

    let t = a.ok("read", json!({ "window": "w1" }));
    assert!(
        t.contains("password field \"Password\" (never read)"),
        "{t}"
    );
    assert!(!t.contains("hunter2"), "{t}");

    a.ok(
        "type",
        json!({ "ref": at(&t, "\"Name\""), "text": "Sokha ភាសា" }),
    );
    a.ok("click", json!({ "ref": at(&t, "Gift wrap") }));
    a.ok("click", json!({ "ref": at(&t, "Save") }));
    assert_eq!(form.next(), "Saved Sokha ភាសា, gift: True");
    let t = a.ok("read", json!({ "window": "w1" }));
    assert!(
        t.contains("Saved Sokha ភាសា") && t.contains("(checked"),
        "{t}"
    );

    // Keys, to the field that has the keyboard.
    a.ok("click", json!({ "ref": at(&t, "\"Name\"") }));
    a.ok("press", json!({ "window": "w1", "key": "End" }));
    a.ok("press", json!({ "window": "w1", "key": "Shift+a" }));
    a.ok("press", json!({ "window": "w1", "key": "!" }));
    a.ok("click", json!({ "ref": at(&t, "Save") }));
    assert_eq!(form.next(), "Saved Sokha ភាសាA!, gift: True");

    // The pointer, where only a place will do.
    let shot = picture(&a.run("screenshot", json!({ "window": "w1" })));
    assert_eq!(shot.width(), 420);
    a.ok("click", json!({ "ref": at(&t, "Canvas") }));
    assert!(form.next().starts_with("press "), "the canvas was clicked");
    assert!(form.next().starts_with("release "));
    a.ok(
        "click",
        json!({ "window": "w1", "at": "100,250", "button": "right" }),
    );
    assert!(form.next().ends_with("b3"));
    form.next();
    a.ok(
        "scroll",
        json!({ "window": "w1", "at": "100,250", "to": "down", "steps": 2 }),
    );
    assert!(form.next().starts_with("scroll "));
    assert!(form.next().starts_with("scroll "));
    a.ok(
        "drag",
        json!({ "window": "w1", "from": "50,250", "to": "150,290" }),
    );
    let (from, to) = (form.next(), form.next());
    assert!(
        from.starts_with("press ") && to.starts_with("release "),
        "{from} {to}"
    );
    assert_ne!(from.split(' ').nth(1), to.split(' ').nth(1));
}

#[test]
fn a_blocked_app_is_refused_by_what_it_is_not_by_its_title() {
    let Some(p) = Private::start() else { return };
    // A password manager with a harmless title: the same form under another program's name.
    let dir = p.dir.join("keepassxc");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("keepassxc.py");
    let src =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../tests/fixtures/computer-form.py");
    std::fs::copy(src, &file).unwrap();
    let blocked = p.run(file, &["--title", "Calculator"]);
    let mut a = agent(&p);
    let t = a.ok("apps", json!({}));
    assert!(
        t.contains("Never allowed:\nkeepassxc: it keeps passwords"),
        "{t}"
    );
    let e = a.engine.app_named("keepassxc").unwrap_err();
    assert!(e.contains("never allowed"), "{e}");
    assert!(a
        .no("click", json!({ "window": "w1", "at": "9,9" }))
        .contains("no window"));

    // It puts itself over an allowed app: neither clicks nor keys reach it.
    let form = p.app(&[]);
    a.allow("computer-form");
    let t = a.ok("apps", json!({}));
    let w = t
        .split("[")
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap()
        .to_string();
    let t = a.ok("read", json!({ "window": w }));
    a.ok("click", json!({ "ref": at(&t, "Canvas") }));
    form.next();
    form.next();
    let (c, root) = p.other();
    let over = xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::ABOVE);
    let kids = c.query_tree(root).unwrap().reply().unwrap().children;
    let theirs = kids.iter().copied().find(|k| {
        let r = c.get_property(
            false,
            *k,
            xproto::AtomEnum::WM_NAME,
            xproto::AtomEnum::ANY,
            0,
            64,
        );
        r.unwrap().reply().unwrap().value == b"Calculator"
    });
    let theirs = theirs.expect("the blocked window");
    // Again and again, as a prompt that wants the front would.
    let stop = Arc::new(AtomicUsize::new(0));
    let done = stop.clone();
    let hog = std::thread::spawn(move || {
        while done.load(Ordering::SeqCst) == 0 {
            let _ = c.configure_window(theirs, &over);
            let _ = c.set_input_focus(xproto::InputFocus::PARENT, theirs, 0u32);
            let _ = c.sync();
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    for _ in 0..3 {
        let e = a.run("click", json!({ "window": w, "at": "100,250" }));
        let k = a.run("press", json!({ "window": w, "key": "x" }));
        for d in [e, k] {
            if d.reply.failed {
                assert!(
                    d.reply.text.contains("Refused") || d.reply.text.contains("front"),
                    "{}",
                    d.reply.text
                );
            }
        }
    }
    stop.store(1, Ordering::SeqCst);
    hog.join().unwrap();
    blocked.quiet();
}

#[test]
fn the_stop_shortcut_ends_an_action_in_the_middle() {
    let Some(p) = Private::start() else { return };
    let _form = p.app(&[]);
    let mut a = agent(&p);
    a.allow("computer-form");
    a.ok("apps", json!({}));
    let t = a.ok("read", json!({ "window": "w1" }));
    a.ok("click", json!({ "ref": at(&t, "Canvas") }));

    let (c, root) = p.other();
    let hand = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        press_stop(&c, root);
        Instant::now()
    });
    // Twenty turns of the wheel over and over would go on for much longer.
    let mut last = String::new();
    let stops = a.flow.stops();
    let until = Instant::now() + Duration::from_secs(10);
    while a.flow.stops() == stops && Instant::now() < until {
        let d = a.run(
            "drag",
            json!({ "window": "w1", "from": "50,250", "to": "150,290" }),
        );
        last = d.reply.text;
    }
    let ended = Instant::now();
    let pressed = hand.join().unwrap();
    assert!(a.stops_heard.load(Ordering::SeqCst) >= 1, "{last}");
    assert!(ended.saturating_duration_since(pressed) < Duration::from_millis(600));
    // No button stays down.
    let (c, root) = p.other();
    let mask = u16::from(c.query_pointer(root).unwrap().reply().unwrap().mask);
    assert_eq!(mask & 0x1f00, 0);
}

#[test]
fn typing_stops_at_once_and_gives_way_to_the_user() {
    let Some(p) = Private::start() else { return };
    let form = p.app(&[]);
    let mut a = agent(&p);
    a.allow("computer-form");
    a.ok("apps", json!({}));
    let t = a.ok("read", json!({ "window": "w1" }));
    a.ok("click", json!({ "ref": at(&t, "\"Name\"") }));

    // Two thousand keys take many seconds: straight to the desk, as `type` does for an app
    // whose fields take no text themselves.
    for stop in [true, false] {
        let (c, root) = p.other();
        let hand = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1_500));
            if stop {
                press_stop(&c, root);
            } else {
                // The user's mouse moves a little.
                c.xtest_fake_input(6, 0, 0, root, 700, 700, 0).unwrap();
                c.sync().unwrap();
            }
        });
        let (typed, why) = type_long(&mut a);
        hand.join().unwrap();
        let why = why.unwrap_err();
        assert!((1..1_900).contains(&typed), "{typed} keys, {why}");
        // Holding Ctrl and Alt down for the shortcut is the user's hand already.
        let by_hand = why.contains("using the mouse or keyboard");
        assert!(by_hand || stop && why.contains("stopped"), "{why}");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(a.stops_heard.load(Ordering::SeqCst), 1, "{why}");
    }
    // The app got what was said to be typed, and not one key more.
    let t = a.ok("read", json!({ "window": "w1" }));
    assert!(!t.contains("Saved"), "{t}");
    form.quiet();
}

fn type_long(a: &mut Agent) -> (usize, Result<(), String>) {
    use wraithgrid_computer::flow::Leave;
    use wraithgrid_computer::guard::Guard;
    use wraithgrid_computer::Desktop as _;
    use wraithgrid_core::agent_tools::computer::Key;
    std::thread::sleep(Duration::from_millis(400));
    let grant = a.grants.of(&a.who);
    let w = a.engine.desk.windows().unwrap().remove(0);
    let (procs, me) = (procs::Procs, procs::me());
    let leave = Leave::new(&a.flow, &grant, Call::new(&a.flow, Arc::default()), true);
    let guard = Guard::new(leave, &procs, &me);
    let keys: Vec<Key> = std::iter::repeat_with(|| Key {
        sym: 'a' as u32,
        label: "a".into(),
        ..Key::default()
    })
    .take(2_000)
    .collect();
    a.flow.set_acting(true);
    a.engine.desk.activate(&w, &guard).unwrap();
    let r = a.engine.desk.keys(&w, &keys, &guard);
    a.flow.set_acting(false);
    r
}

#[test]
fn a_picture_shows_the_one_window_without_its_password() {
    let Some(p) = Private::start() else { return };
    let _form = p.app(&[]);
    let mut a = agent(&p);
    a.allow("computer-form");
    a.ok("apps", json!({}));
    let d = a.run("screenshot", json!({ "window": "w1" }));
    assert!(
        d.reply.text.contains("Password fields are black"),
        "{}",
        d.reply.text
    );
    let img = picture(&d);
    // The field, by the form's layout, is all black; the one above it isn't.
    let black = |y: u32| (30..390).all(|x| img.get_pixel(x, y).0 == [0, 0, 0]);
    assert!(black(110) && black(119) && black(130));
    assert!(!black(54));

    // Something of another program over it: no picture rather than theirs.
    let (c, root) = p.other();
    let id = c.generate_id().unwrap();
    let aux = xproto::CreateWindowAux::new()
        .override_redirect(1)
        .background_pixel(0x00ff_0000);
    let class = xproto::WindowClass::INPUT_OUTPUT;
    c.create_window(24, id, root, 200, 200, 60, 60, 0, class, 0, &aux)
        .unwrap();
    c.map_window(id).unwrap();
    c.sync().unwrap();
    let e = a.no("screenshot", json!({ "window": "w1" }));
    assert!(e.contains("covers part"), "{e}");
    // While something holds the keyboard, keys would go there.
    c.destroy_window(id).unwrap();
    let mode = xproto::GrabMode::ASYNC;
    c.grab_keyboard(false, root, 0u32, mode, mode)
        .unwrap()
        .reply()
        .unwrap();
    let e = a.no("press", json!({ "window": "w1", "key": "x" }));
    assert!(e.contains("holds the mouse or keyboard"), "{e}");
}

#[test]
fn the_sign_shows_and_lets_clicks_through_and_the_stop_shortcut_may_be_taken() {
    let Some(p) = Private::start() else { return };
    let form = p.app(&[]);
    let (c, root) = p.other();
    let mut a = agent(&p);
    a.allow("computer-form");
    a.ok("apps", json!({}));
    let t = a.ok("read", json!({ "window": "w1" }));
    let sign = |c: &RustConnection| {
        let kids = c.query_tree(root).unwrap().reply().unwrap().children;
        kids.into_iter().rev().find(|k| {
            let shown = c.get_window_attributes(*k).unwrap().reply();
            shown.is_ok_and(|a| a.map_state == xproto::MapState::VIEWABLE)
        })
    };
    let top = sign(&c).unwrap();
    let g = c.get_geometry(top).unwrap().reply().unwrap();
    assert_eq!(
        (g.x, g.y, g.width, g.height),
        (350, 0, 300, 24),
        "the sign is on top"
    );
    // The app's window goes under it: the canvas is at the sign's place.
    let win = c.query_tree(root).unwrap().reply().unwrap().children;
    let win = win.into_iter().find(|k| {
        let g = c.get_geometry(*k).unwrap().reply().unwrap();
        (g.width, g.height) == (420, 420)
    });
    let up = xproto::ConfigureWindowAux::new().x(300).y(-270);
    c.configure_window(win.unwrap(), &up).unwrap();
    c.sync().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    a.ok("click", json!({ "ref": at(&t, "Canvas") }));
    assert!(form.next().starts_with("press "));

    // One more listener finds the first shortcut taken and uses the next; when all are, it
    // doesn't start.
    let paint = || Arc::new(|_: &str, _: f64| None);
    let open = || linux::open(&p.place, Arc::new(Flow::default()), paint(), || {});
    let (second, third) = (open().unwrap(), open().unwrap());
    assert_ne!(second.watch.shortcut, third.watch.shortcut);
    let e = open().err().expect("no shortcut left");
    assert!(e.contains("shortcut"), "{e}");
}

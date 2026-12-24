//! A run played through with real processes (#282): the coordinator is a fake claude, its
//! workers a fake qwen and a fake agy (`tests/fixtures/fake-team.sh`), driven by the app's chat
//! engine. The coordinator gives its orders with the real `wraithgrid team` command: this file
//! runs as that command when its first argument is `team`. Only the window and the host are
//! stand-ins: the loop below, and a socket that passes `gui` frames on as the host does.

#[cfg(not(unix))]
fn main() {}

#[cfg(unix)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "team") {
        std::process::exit(play::command(&args));
    }
    // As the test runner calls it: `--list` for names, else a filter.
    let tests: [(&str, fn()); 3] = [
        ("a_goal_of_three_tasks", play::a_goal_of_three_tasks),
        (
            "a_crash_a_hang_and_a_limit",
            play::a_crash_a_hang_and_a_limit,
        ),
        (
            "a_worker_switched_keeps_its_task",
            play::a_worker_switched_keeps_its_task,
        ),
    ];
    if args.iter().any(|a| a == "--list") {
        return tests.iter().for_each(|(n, _)| println!("{n}: test"));
    }
    let filter = args.iter().find(|a| !a.starts_with('-'));
    for (name, run) in tests {
        if filter.is_none_or(|f| name.contains(f.as_str())) {
            run();
            println!("test {name} ... ok");
        }
    }
}

#[cfg(unix)]
mod play {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use serde_json::{json, Value};
    use wraithgrid_chat::composer::turn_failed;
    use wraithgrid_chat::said::said;
    use wraithgrid_chat::{chat_adapter_for, ChatEvent, ChatLaunch, ChatSession, ChatThread};
    use wraithgrid_core::chats::Refusal;
    use wraithgrid_core::cli::{run_cli, CliDeps, TEAM_ACTION, TEAM_ENV};
    use wraithgrid_core::host::client::connect_socket;
    use wraithgrid_team::*;

    const SOCKET: &str = "WG_TEST_SOCKET";

    /// `wraithgrid team …`, with command-line access off, as it is by default.
    pub fn command(args: &[String]) -> i32 {
        let socket = PathBuf::from(std::env::var(SOCKET).expect("a socket"));
        run_cli(
            args,
            CliDeps {
                connect: Box::new(move || connect_socket(&socket)),
                read_token: Box::new(|| Ok("t".into())),
                read_config: Box::new(|| None),
                app_version: "test".into(),
                cwd: "/".into(),
                pane: std::env::var("WRAITHGRID_PANE").ok(),
                team: std::env::var(TEAM_ENV).ok(),
                out: Box::new(|t| println!("{t}")),
                err: Box::new(|t| eprintln!("{t}")),
                sleep: Box::new(std::thread::sleep),
                tty: None,
            },
        )
    }

    fn now() -> i64 {
        let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        d.as_millis() as i64
    }

    struct Chat {
        cli: String,
        cwd: PathBuf,
        env: Vec<(String, String)>,
        session: ChatSession,
        events: Receiver<ChatEvent>,
        thread: ChatThread,
        crashed: Option<String>,
    }

    impl Chat {
        fn start(cli: &str, cwd: &Path, env: Vec<(String, String)>) -> Chat {
            let fake =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/fixtures/fake-team.sh");
            let mut launch = ChatLaunch::new(fake, cwd);
            launch.env = std::env::vars().chain(env.clone()).collect();
            launch.stop_grace = Duration::from_millis(300);
            let adapter = chat_adapter_for(cli).unwrap();
            let (session, events) = ChatSession::start(launch, adapter).expect("starts");
            Chat {
                cli: cli.into(),
                cwd: cwd.into(),
                env,
                session,
                events,
                thread: ChatThread::new(),
                crashed: None,
            }
        }

        fn send(&mut self, text: &str) {
            if !self.session.is_running() {
                let thread = std::mem::replace(&mut self.thread, ChatThread::new());
                *self = Chat::start(&self.cli, &self.cwd, self.env.clone());
                self.thread = thread;
            }
            self.thread.add_user_message(text, 0, now());
            assert!(self.session.send(text, &[], &[]));
        }

        fn take_events(&mut self) {
            while let Ok(e) = self.events.try_recv() {
                if let ChatEvent::Exit { code, error, .. } = &e {
                    let bad = code.filter(|c| *c != 0).map(|c| format!("Exit code {c}."));
                    self.crashed = error.clone().or(bad);
                }
                self.thread.update(&e, now());
            }
        }

        fn now(&self) -> Now {
            if let Some(t) = self.thread.pending_approval() {
                Now::NeedsYou(t.name.clone())
            } else if self.thread.busy {
                Now::Working
            } else if let Some(why) = &self.crashed {
                Now::Failed(why.clone())
            } else if turn_failed(&self.thread.items) {
                let last = said(&self.thread.items, 1, false).pop();
                Now::Failed(last.map_or(String::new(), |m| m.text))
            } else {
                Now::Idle
            }
        }
    }

    type Asked = (Value, Sender<Value>);

    /// The host's part: a socket that passes each `gui` action to the window and its reply back.
    fn host(socket: &Path) -> Receiver<Asked> {
        let listener = UnixListener::bind(socket).unwrap();
        let (tx, rx) = channel::<Asked>();
        std::thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let mut out = stream.try_clone().unwrap();
                    for line in BufReader::new(stream).lines().map_while(Result::ok) {
                        let f: Value = serde_json::from_str(&line).unwrap();
                        let answer = match f["t"].as_str() {
                            Some("hello") => {
                                assert_eq!(f["role"], "cli");
                                json!({ "t": "welcome", "protocol": 1, "appVersion": "x", "pid": 1 })
                            }
                            Some("gui") => {
                                let (reply, got) = channel();
                                tx.send((f["action"].clone(), reply)).unwrap();
                                let result = got.recv().unwrap();
                                json!({ "t": "reply", "id": f["id"], "reply": { "ok": true, "result": result } })
                            }
                            _ => continue,
                        };
                        if writeln!(out, "{answer}").is_err() {
                            return;
                        }
                    }
                });
            }
        });
        rx
    }

    /// The window's part (`shell/coordinator.rs`).
    struct Window {
        dir: PathBuf,
        board: Board,
        chats: RefCell<HashMap<String, Chat>>,
        asked: Receiver<Asked>,
        /// Milliseconds the board's clock is ahead: a hang without the wait.
        ahead: i64,
        /// What the coordinator was told, and the most workers seen working at once.
        told: Vec<String>,
        most: usize,
    }

    impl Eyes for Window {
        fn chat(&self, id: &str) -> Option<Now> {
            self.chats.borrow().get(id).map(Chat::now)
        }
        fn answer(&self, id: &str) -> String {
            let chats = self.chats.borrow();
            let last = said(&chats[id].thread.items, 20, false);
            let mut said = last.into_iter().rev().filter(|m| m.role == "assistant");
            said.next().map_or(String::new(), |m| m.text)
        }
        fn full(&self, _: &str, _: Option<&str>, _: i64) -> Option<String> {
            None
        }
    }

    impl Window {
        fn open(name: &str, goal: &str) -> Window {
            let dir = std::env::temp_dir().join(format!("wgt-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("lead")).unwrap();
            let git = |args: &[&str]| {
                let ok = Command::new("git").args(args).current_dir(&dir).output();
                assert!(ok.unwrap().status.success(), "git {args:?}");
            };
            git(&["init", "-q", "repo"]);
            let user = ["-c", "user.name=T", "-c", "user.email=t@example.invalid"];
            let first = ["commit", "-q", "--allow-empty", "-m", "first"];
            git(&[&["-C", "repo"], &user[..], &first[..]].concat());
            let asked = host(&dir.join("s"));
            let worker = |agent: &str, role: &str, cli: &str| Worker {
                agent: agent.into(),
                role: role.into(),
                cli: cli.into(),
                branch: format!("team/{agent}"),
                ..Worker::default()
            };
            let workers = vec![
                worker("b", "Builder", "qwen"),
                worker("t", "Test writer", "agy"),
            ];
            let me = ("c".into(), "Lead".into());
            let mut board = Board::new(
                goal.into(),
                me,
                workers,
                Limits::default(),
                Key::new().unwrap(),
            );
            board.coordinator = "lead".into();
            let exe = std::env::current_exe().unwrap();
            let command = format!("'{}'", exe.display());
            let brief = coordinator_brief(&board, "", &command);
            let env = vec![
                (SOCKET.into(), dir.join("s").display().to_string()),
                ("WRAITHGRID_PANE".into(), "lead".into()),
                (TEAM_ENV.into(), board.key_for("lead").unwrap().into()),
            ];
            let mut lead = Chat::start("claude", &dir.join("lead"), env);
            lead.send(&brief);
            Window {
                dir,
                board,
                chats: RefCell::new(HashMap::from([("lead".into(), lead)])),
                asked,
                ahead: 0,
                told: vec![],
                most: 0,
            }
        }

        fn tick(&mut self) {
            for c in self.chats.borrow_mut().values_mut() {
                c.take_events();
            }
            while let Ok((action, reply)) = self.asked.try_recv() {
                assert_eq!(action["kind"], TEAM_ACTION);
                let (r, acts) = match self.board.allows(&action) {
                    true => self.board.order(&action),
                    false => (Refusal::Failed.reply("no"), vec![]),
                };
                self.act(acts);
                let _ = reply.send(r);
            }
            let mut board = std::mem::take(&mut self.board);
            let acts = board.step(now() + self.ahead, self);
            self.board = board;
            let working = |s: &State| matches!(s, State::Working | State::NeedsYou);
            let n = self
                .board
                .tasks
                .iter()
                .filter(|t| working(&t.state))
                .count();
            self.most = self.most.max(n);
            self.act(acts);
            std::thread::sleep(Duration::from_millis(20));
        }

        fn act(&mut self, acts: Vec<Act>) {
            for act in acts {
                let mut chats = self.chats.borrow_mut();
                match act {
                    Act::Send {
                        task,
                        agent,
                        branch,
                        chat,
                        text,
                    } => {
                        let id = chat.unwrap_or_else(|| {
                            let tree = self.dir.join(&agent);
                            let made = Command::new("git")
                                .args(["-C", "repo", "worktree", "add", "-q", "-b", &branch])
                                .arg(&tree)
                                .current_dir(&self.dir)
                                .output();
                            assert!(made.unwrap().status.success());
                            let cli = &self.board.worker(&agent).unwrap().cli;
                            let id = format!("chat-{agent}");
                            chats.insert(id.clone(), Chat::start(cli, &tree, vec![]));
                            id
                        });
                        chats.get_mut(&id).unwrap().send(&text);
                        self.board.sent(&task, &id);
                    }
                    Act::Stop { chat } => {
                        let c = chats.get_mut(&chat).unwrap();
                        c.session.stop();
                        for e in wraithgrid_chat::interrupted_events() {
                            c.thread.update(&e, now());
                        }
                    }
                    Act::Tell { text } => {
                        self.told.push(text.clone());
                        chats.get_mut("lead").unwrap().send(&text);
                        self.board.told();
                    }
                }
            }
        }

        fn until(&mut self, what: &str, done: impl Fn(&Window) -> bool) {
            let end = Instant::now() + Duration::from_secs(40);
            while !done(self) {
                let tasks = &self.board.tasks;
                assert!(Instant::now() < end, "{what}: {tasks:#?}\n{:?}", self.told);
                self.tick();
            }
        }

        fn state(&self, id: &str) -> Option<State> {
            self.board.task(id).map(|t| t.state)
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            for c in self.chats.borrow().values() {
                c.session.stop();
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    pub fn a_goal_of_three_tasks() {
        let mut w = Window::open("goal", "Add a parser");
        w.until("it finishes", |w| !w.board.on());
        assert_eq!(w.board.ended, Some(End::Finished));
        assert_eq!(w.board.summary(), "3 of 3 done", "{:#?}", w.board.tasks);
        let answer = |id: &str| w.board.task(id).unwrap().answer.clone();
        assert_eq!(answer("t1"), "Wrote parser.txt as qwen on team/b.");
        assert_eq!(answer("t2"), "Wrote tests.txt as agy on team/t.");
        assert_eq!(answer("t3"), "Wrote docs.txt as qwen on team/b.");
        assert_eq!(w.board.task("t2").unwrap().after, ["t1"]);
        assert!(w.most <= 2);
        // Each on its own branch; nothing reached the project's.
        assert!(w.dir.join("b/parser.txt").exists() && w.dir.join("t/tests.txt").exists());
        assert!(!w.dir.join("t/parser.txt").exists() && !w.dir.join("repo/parser.txt").exists());
        // The one that waited was told what it builds on, quoted; the coordinator too.
        let chats = w.chats.borrow();
        let tests = said(&chats["chat-t"].thread.items, 20, false);
        assert!(tests[0]
            .text
            .contains("\n> Wrote parser.txt as qwen on team/b."));
        assert!(w.told[0].contains("\n> Wrote parser.txt"));
    }

    pub fn a_crash_a_hang_and_a_limit() {
        let mut w = Window::open("trouble", "trouble");
        let failed = Some(State::Failed);
        w.until("the crash and the limit", |w| {
            w.state("t1") == failed && w.state("t3") == failed
        });
        assert_eq!(
            w.state("t2"),
            Some(State::Working),
            "the hang held nothing back"
        );
        w.ahead = 31 * 60_000;
        w.until("the hang", |w| w.state("t2") == failed);
        w.ahead = 0;
        w.until("it ends", |w| !w.board.on());
        assert_eq!(w.board.summary(), "0 of 3 done, 3 failed");
        let told = w.told.join("\n");
        assert!(
            told.contains("t1 \"Goes down\" (Builder) stopped:\n> "),
            "{told}"
        );
        assert!(told.contains("> No answer after 30 min"), "{told}");
        assert!(told.contains("hit your limit"), "{told}");
    }

    /// Continue as… to an account of another CLI after a limit: a new process under the same
    /// chat id (`core::chats`), and the task goes on there.
    pub fn a_worker_switched_keeps_its_task() {
        let mut w = Window::open("switch", "trouble");
        w.until("the limit", |w| {
            w.chats.borrow().get("chat-b").is_some_and(
                |c| matches!(c.now(), Now::Failed(why) if why.contains("hit your limit")),
            )
        });
        assert_eq!(w.state("t3"), Some(State::Working));
        {
            let mut chats = w.chats.borrow_mut();
            let old = chats.remove("chat-b").unwrap();
            old.session.stop();
            let mut next = Chat::start("claude", &old.cwd, vec![]);
            next.send("write docs.txt");
            chats.insert("chat-b".into(), next);
        }
        w.until("the task's answer", |w| w.state("t3") == Some(State::Done));
        let t = w.board.task("t3").unwrap();
        assert_eq!(t.answer, "Wrote docs.txt as claude on team/b.");
    }
}

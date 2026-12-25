//! Jobs that start from GitHub or a webhook (#284), against a made-up `gh` and a real local
//! listener: one run for each event, also after the app was closed, and never two; only people
//! with write access; the hour's limit; what a refused call leaves in the log.

mod common;

use std::cell::RefCell;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::job;
use serde_json::{json, Value};
use wraithgrid_core::config::{ScheduleRun, ScheduleTarget, ScheduleWhen, ScheduledJob};
use wraithgrid_core::event_job::{EventKind, EventTrigger};
use wraithgrid_git::GitError;
use wraithgrid_schedule::events::{run_prompt, Engine, Event, JobHere, Tools, QUEUE_MAX};
use wraithgrid_schedule::{after_event_run, start_run, AccountRef, RunContext, RunStart};

const MIN: i64 = 60_000;
const T0: i64 = 1_800_000_000_000;

fn event_job(on: EventKind, change: impl FnOnce(&mut EventTrigger)) -> ScheduledJob {
    let mut t = EventTrigger::new(on);
    t.repo = "o/r".into();
    change(&mut t);
    ScheduledJob {
        when: ScheduleWhen::Event(Box::new(t)),
        ..job("j-1")
    }
}

/// GitHub as the test sets it: the answers of `pulls`, `issues`, `events` and `graphql`, who
/// can write, and whether it can be reached.
#[derive(Default)]
struct Hub {
    pulls: RefCell<Vec<Value>>,
    issues: RefCell<Vec<Value>>,
    labels: RefCell<Vec<Value>>,
    checks: RefCell<Vec<Value>>,
    down: RefCell<bool>,
    calls: RefCell<usize>,
}

impl Hub {
    fn answer(&self, args: &[&str]) -> Result<String, GitError> {
        *self.calls.borrow_mut() += 1;
        if *self.down.borrow() {
            return Err(GitError {
                message: "failed".into(),
                stderr: "error connecting to api.github.com".into(),
                ..GitError::default()
            });
        }
        let line = args.join(" ");
        let list = |l: &RefCell<Vec<Value>>| Ok(Value::from(l.borrow().clone()).to_string());
        if line.contains("history(") {
            Ok(json!({ "data": { "repository": { "on": null } } }).to_string())
        } else if line.contains("graphql") {
            let nodes = self.checks.borrow().clone();
            Ok(json!({ "data": { "repository": {
                "list": { "nodes": [{ "number": 5, "title": "T", "updatedAt": "2027-01-15T08:00:00Z",
                    "headRefName": "fix", "baseRefName": "main", "author": { "login": "ann" },
                    "commits": { "nodes": [{ "commit": { "oid": "abcdef1",
                        "statusCheckRollup": { "contexts": { "nodes": nodes } } } }] } }] } } } })
            .to_string())
        } else if line.contains("/permission") {
            Ok(if line.contains("/ann/") {
                "write"
            } else {
                "read"
            }
            .into())
        } else if line.contains("/pulls?") {
            list(&self.pulls)
        } else if line.contains("/issues/events?") {
            list(&self.labels)
        } else if line.contains("/issues?") {
            list(&self.issues)
        } else {
            panic!("asked for {line}")
        }
    }
}

struct App {
    dir: tempfile::TempDir,
    engine: Arc<Engine>,
    log: Arc<Mutex<Vec<String>>>,
    hub: Hub,
    /// The job as the config has it.
    job: ScheduledJob,
    /// Events a run was started for.
    ran: Vec<String>,
}

impl App {
    fn new(job: ScheduledJob) -> App {
        let dir = tempfile::tempdir().unwrap();
        let log: Arc<Mutex<Vec<String>>> = Arc::default();
        App {
            engine: open(dir.path(), &job, &log),
            dir,
            log,
            hub: Hub::default(),
            job,
            ran: vec![],
        }
    }

    /// Closed and started again.
    fn restart(&mut self) {
        self.engine = open(self.dir.path(), &self.job, &self.log);
    }

    fn here(&self) -> Vec<JobHere> {
        vec![JobHere {
            job: self.job.clone(),
            folder: None,
        }]
    }

    fn step(&self, now: i64) -> Vec<(String, ScheduleRun)> {
        let gh = |args: &[&str], _: &Path, _: bool| self.hub.answer(args);
        let git = |_: &[&str], _: &Path, _: bool| Err(GitError::new("no git here"));
        let tools = Tools {
            git: &git,
            gh: &gh,
            home: Path::new("."),
        };
        self.engine.step(&self.here(), &tools, now)
    }

    /// A tick as the window does it: look, then start what may start.
    fn tick(&mut self, now: i64) {
        self.step(now);
        while let Some(e) = self.engine.ready(&self.job, now) {
            assert!(self.engine.take(&self.job.id, &e.key, now));
            self.ran.push(e.cause());
            self.engine.started(&self.job.id, true);
        }
    }
}

fn open(dir: &Path, job: &ScheduledJob, log: &Arc<Mutex<Vec<String>>>) -> Arc<Engine> {
    let log = log.clone();
    Engine::open(
        file(dir),
        std::slice::from_ref(job),
        T0,
        Box::new(move |l| log.lock().unwrap().push(l.into())),
    )
}

fn file(dir: &Path) -> PathBuf {
    dir.join("schedule-events.json")
}

fn pull(number: u64, sha: &str, author: &str, at: &str) -> Value {
    json!({ "number": number, "title": format!("PR {number}"), "at": at, "author": author, "head": "fix",
        "sha": sha, "base": "main", "labels": [], "state": "open" })
}

#[test]
fn a_pull_request_starts_one_run_when_opened_and_one_for_each_push() {
    let mut a = App::new(event_job(EventKind::PullRequest, |_| {}));
    *a.hub.pulls.borrow_mut() = vec![pull(1, "aaaaaaa", "ann", "2027-01-15T08:00:00Z")];
    a.tick(T0);
    assert!(a.ran.is_empty(), "the first look starts nothing");
    a.hub
        .pulls
        .borrow_mut()
        .insert(0, pull(2, "bbbbbbb", "ann", "2027-01-15T08:01:00Z"));
    a.tick(T0 + MIN);
    assert!(a.ran.is_empty(), "asked every five minutes only");
    a.tick(T0 + 5 * MIN);
    assert_eq!(a.ran, ["#2 opened: PR 2"]);
    a.tick(T0 + 10 * MIN);
    assert_eq!(a.ran.len(), 1, "the same again is no event");
    // A push to the old one, while the app is closed.
    a.hub.pulls.borrow_mut()[1] = pull(1, "ccccccc", "ann", "2027-01-15T09:00:00Z");
    a.restart();
    a.tick(T0 + 600 * MIN);
    a.restart();
    a.tick(T0 + 700 * MIN);
    assert_eq!(a.ran, ["#2 opened: PR 2", "#1 updated: PR 1"]);
}

#[test]
fn issues_and_labels_and_failed_checks_once_each_across_a_restart() {
    let issue = |n: u64| json!({ "number": n, "title": "t", "at": "2027-01-15T08:00:00Z", "author": "ann", "labels": [], "state": "open", "pr": false });
    let mut a = App::new(event_job(EventKind::Issue, |_| {}));
    *a.hub.issues.borrow_mut() = vec![issue(1)];
    a.tick(T0);
    a.restart();
    a.hub.issues.borrow_mut().insert(0, issue(2));
    a.tick(T0 + 60 * MIN);
    a.restart();
    a.tick(T0 + 120 * MIN);
    assert_eq!(a.ran, ["#2 opened: t"]);

    // Opened by someone without access, labelled by someone with it: whose doing it is counts.
    let label = |id: u64, actor: &str, label: &str| json!({ "event": "labeled", "id": id, "at": "2027-01-15T08:00:00Z", "actor": actor, "label": label, "number": id, "title": "t", "author": "eve", "state": "open", "pr": false });
    let mut a = App::new(event_job(EventKind::Issue, |t| t.label = "ai".into()));
    a.tick(T0);
    *a.hub.labels.borrow_mut() = vec![
        label(9, "eve", "ai"),
        label(8, "ann", "docs"),
        label(7, "ann", "AI"),
    ];
    a.tick(T0 + 5 * MIN);
    a.restart();
    a.tick(T0 + 60 * MIN);
    assert_eq!(a.ran, ["#7 labelled: t"]);

    let check = |id: u64, name: &str, at: &str| json!({ "__typename": "CheckRun", "databaseId": id, "name": name, "status": "COMPLETED", "conclusion": "FAILURE", "completedAt": at });
    let mut a = App::new(event_job(EventKind::CheckFailed, |t| {
        t.check = "test*".into()
    }));
    *a.hub.checks.borrow_mut() = vec![check(1, "test", "2027-01-15T07:00:00Z")];
    a.tick(T0);
    a.hub.checks.borrow_mut().extend([
        check(2, "test (mac)", "2027-01-15T08:05:00Z"),
        check(3, "lint", "2027-01-15T08:05:00Z"),
        // An old failure that only now came into view.
        check(4, "test (win)", "2026-11-01T00:00:00Z"),
    ]);
    a.restart();
    a.tick(T0 + 60 * MIN);
    a.tick(T0 + 120 * MIN);
    assert_eq!(a.ran, ["test (mac) failed on #5"]);
}

#[test]
fn a_failed_check_waits_for_its_report() {
    let mut a = App::new(event_job(EventKind::CheckFailed, |_| {}));
    a.step(T0);
    *a.hub.checks.borrow_mut() = vec![
        json!({ "__typename": "StatusContext", "context": "ci/x", "state": "FAILURE",
        "createdAt": "2027-01-15T08:05:00Z", "targetUrl": "https://ci.example/7" }),
    ];
    a.step(T0 + 5 * MIN);
    let e = a.engine.ready(&a.job, T0 + 5 * MIN).unwrap();
    assert!(e.report.contains("ci/x") && e.report.contains("pull request #5 (fix into main)"));
    let prompt = run_prompt("Fix it", Some(&e));
    assert!(prompt.contains("\"checkReport\":"));

    // Without the text (the app closed before it was read) it isn't ready, but still next.
    let saved = std::fs::read_to_string(file(a.dir.path())).unwrap();
    let mut saved: Value = serde_json::from_str(&saved).unwrap();
    saved["jobs"]["j-1"]["pending"][0]["report"] = "".into();
    std::fs::write(file(a.dir.path()), saved.to_string()).unwrap();
    a.restart();
    assert!(a.engine.ready(&a.job, T0 + 6 * MIN).is_none());
    a.step(T0 + 6 * MIN);
    assert_eq!(a.engine.ready(&a.job, T0 + 6 * MIN), Some(e));
}

#[test]
fn an_issue_opened_with_two_of_the_labels_is_one_run() {
    let label = |id: u64, label: &str, at: &str| json!({ "event": "labeled", "id": id, "at": at, "actor": "ann", "label": label, "number": 7, "title": "t", "author": "ann", "state": "open", "pr": false });
    let mut a = App::new(event_job(EventKind::Issue, |t| t.label = "ai, bug".into()));
    a.tick(T0);
    *a.hub.labels.borrow_mut() = vec![
        label(3, "ai", "2027-01-15T09:00:00Z"),
        label(2, "bug", "2027-01-15T08:01:00Z"),
        label(1, "ai", "2027-01-15T08:00:59Z"),
    ];
    a.tick(T0 + 90 * MIN);
    a.tick(T0 + 180 * MIN);
    assert_eq!(a.ran, ["#7 labelled: t"; 2], "again an hour later is new");
}

#[test]
fn only_people_with_write_access_unless_the_job_says_anyone() {
    let eve = || pull(3, "ddddddd", "eve", "2027-01-15T08:00:00Z");
    let mut a = App::new(event_job(EventKind::PullRequest, |_| {}));
    a.tick(T0);
    a.hub.pulls.borrow_mut().push(eve());
    a.tick(T0 + 5 * MIN);
    assert!(a.ran.is_empty());
    let note = a.engine.status(&a.job, T0).note;
    assert_eq!(note, "#3 left out: eve has no write access to o/r.");

    let mut a = App::new(event_job(EventKind::PullRequest, |t| t.anyone = true));
    a.tick(T0);
    a.hub.pulls.borrow_mut().push(eve());
    a.tick(T0 + 5 * MIN);
    assert_eq!(a.ran.len(), 1);
}

#[test]
fn a_failed_look_loses_nothing_and_asks_less_often() {
    let mut a = App::new(event_job(EventKind::PullRequest, |t| t.every = 1));
    a.tick(T0);
    a.hub
        .pulls
        .borrow_mut()
        .push(pull(2, "bbbbbbb", "ann", "2027-01-15T08:00:00Z"));
    *a.hub.down.borrow_mut() = true;
    a.tick(T0 + MIN);
    assert!(a.engine.status(&a.job, T0).error.contains("connecting"));
    let calls = *a.hub.calls.borrow();
    a.tick(T0 + 2 * MIN);
    assert_eq!(
        *a.hub.calls.borrow(),
        calls,
        "it waits longer after a failure"
    );
    *a.hub.down.borrow_mut() = false;
    a.tick(T0 + 4 * MIN);
    assert_eq!(a.ran.len(), 1);
    assert_eq!(a.engine.status(&a.job, T0).error, "");

    // Also before the first look ever worked.
    let mut a = App::new(event_job(EventKind::PullRequest, |t| t.every = 1));
    *a.hub.down.borrow_mut() = true;
    a.tick(T0);
    a.tick(T0 + MIN / 12);
    a.tick(T0 + MIN);
    assert_eq!(*a.hub.calls.borrow(), 1);
    // Another repository is asked for at once.
    if let ScheduleWhen::Event(t) = &mut a.job.when {
        t.repo = "o/r2".into();
    }
    a.tick(T0 + MIN + 1);
    assert_eq!(*a.hub.calls.borrow(), 2);
}

#[test]
fn an_hour_has_only_so_many_runs_and_the_rest_wait_for_the_next() {
    let mut a = App::new(event_job(EventKind::PullRequest, |t| t.per_hour = 2));
    a.tick(T0);
    *a.hub.pulls.borrow_mut() = (1..=5)
        .rev()
        .map(|n| pull(n, &format!("aaaaaa{n}"), "ann", "2027-01-15T08:00:00Z"))
        .collect();
    a.tick(T0 + 5 * MIN);
    assert_eq!(
        a.ran,
        ["#1 opened: PR 1", "#2 opened: PR 2"],
        "oldest first"
    );
    let s = a.engine.status(&a.job, T0 + 5 * MIN);
    assert_eq!((s.waiting, s.full_until), (3, Some(T0 + 65 * MIN)));
    a.restart();
    a.tick(T0 + 64 * MIN);
    assert_eq!(a.ran.len(), 2);
    a.tick(T0 + 65 * MIN);
    assert_eq!(a.ran.len(), 4);
    a.tick(T0 + 125 * MIN);
    assert_eq!(a.ran.len(), 5);
}

#[test]
fn a_full_queue_leaves_the_rest_on_github_until_there_is_room() {
    let mut a = App::new(event_job(EventKind::PullRequest, |t| t.per_hour = 60));
    a.tick(T0);
    let n = QUEUE_MAX as u64 + 7;
    *a.hub.pulls.borrow_mut() = (1..=n)
        .rev()
        .map(|n| pull(n, &format!("aaaa{n:04}"), "ann", "2027-01-15T08:00:00Z"))
        .collect();
    a.step(T0 + 5 * MIN);
    assert_eq!(a.engine.status(&a.job, T0).waiting, QUEUE_MAX);
    a.tick(T0 + 10 * MIN);
    a.tick(T0 + 80 * MIN);
    a.tick(T0 + 160 * MIN);
    assert_eq!(a.ran.len(), n as usize);
    let mut once = a.ran.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), n as usize);
}

#[test]
fn a_job_switched_off_or_given_other_filters_starts_over() {
    let mut a = App::new(event_job(EventKind::PullRequest, |_| {}));
    a.tick(T0);
    a.job.enabled = false;
    a.hub
        .pulls
        .borrow_mut()
        .push(pull(2, "bbbbbbb", "ann", "2027-01-15T08:00:00Z"));
    a.tick(T0 + 5 * MIN);
    a.job.enabled = true;
    a.tick(T0 + 10 * MIN);
    a.tick(T0 + 20 * MIN);
    assert!(
        a.ran.is_empty(),
        "what came while it was off is not caught up on"
    );

    // Waiting for the hour, then the author filter changes: not for the job as it is now.
    a.hub
        .pulls
        .borrow_mut()
        .insert(0, pull(3, "ccccccc", "ann", "2027-01-15T08:10:00Z"));
    a.step(T0 + 30 * MIN);
    assert!(a.engine.ready(&a.job, T0 + 30 * MIN).is_some());
    if let ScheduleWhen::Event(t) = &mut a.job.when {
        t.author = "bo".into();
    }
    a.tick(T0 + 31 * MIN);
    a.tick(T0 + 60 * MIN);
    assert!(a.ran.is_empty());

    // Another repository or project: what waits is not started, also before the next look.
    let mut a = App::new(event_job(EventKind::PullRequest, |_| {}));
    a.tick(T0);
    a.hub
        .pulls
        .borrow_mut()
        .push(pull(2, "bbbbbbb", "ann", "2027-01-15T08:00:00Z"));
    let now = T0 + 5 * MIN;
    a.step(now);
    assert!(a.engine.ready(&a.job, now).is_some());
    let mut other = a.job.clone();
    other.ws_id = "w-2".into();
    assert!(a.engine.ready(&other, now).is_none());
    if let ScheduleWhen::Event(t) = &mut a.job.when {
        t.repo = "o/other".into();
    }
    assert!(a.engine.ready(&a.job, now).is_none());
    a.tick(now + 1);
    a.tick(now + 60 * MIN);
    assert!(a.ran.is_empty());
}

#[test]
fn a_crash_as_a_run_starts_never_repeats_it_and_says_so() {
    let mut a = App::new(event_job(EventKind::PullRequest, |_| {}));
    a.tick(T0);
    a.hub
        .pulls
        .borrow_mut()
        .push(pull(2, "bbbbbbb", "ann", "2027-01-15T08:00:00Z"));
    let now = T0 + 5 * MIN;
    a.step(now);
    let e = a.engine.ready(&a.job, now).unwrap();
    assert!(a.engine.take(&a.job.id, &e.key, now));
    assert!(!a.engine.take(&a.job.id, &e.key, now), "only once");
    // Gone before the run was in the config.
    a.restart();
    let runs = a.step(now + MIN);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].1.result, "failed");
    assert_eq!(runs[0].1.started_by, "#2 opened: PR 2");
    assert!(a.engine.ready(&a.job, now + 90 * MIN).is_none());

    // Gone after it: nothing to say.
    let mut a = App::new(event_job(EventKind::PullRequest, |_| {}));
    a.tick(T0);
    a.hub
        .pulls
        .borrow_mut()
        .push(pull(2, "bbbbbbb", "ann", "2027-01-15T08:00:00Z"));
    a.step(now);
    a.engine.take(&a.job.id, &e.key, now);
    a.job.runs = vec![wraithgrid_schedule::running(now, "p-1", "")];
    a.restart();
    assert!(a.step(now + MIN).is_empty());
}

#[test]
fn nothing_starts_when_it_cannot_be_written_down() {
    let mut a = App::new(event_job(EventKind::PullRequest, |_| {}));
    a.tick(T0);
    a.hub
        .pulls
        .borrow_mut()
        .push(pull(2, "bbbbbbb", "ann", "2027-01-15T08:00:00Z"));
    let now = T0 + 5 * MIN;
    a.step(now);
    let e = a.engine.ready(&a.job, now).unwrap();
    // A folder where the file should be: the rename fails for every user.
    std::fs::remove_file(file(a.dir.path())).unwrap();
    std::fs::create_dir_all(file(a.dir.path()).join("x")).unwrap();
    assert!(!a.engine.take(&a.job.id, &e.key, now));
    assert_eq!(a.engine.ready(&a.job, now), Some(e.clone()));
    std::fs::remove_dir_all(file(a.dir.path())).unwrap();
    assert!(a.engine.take(&a.job.id, &e.key, now));
}

#[test]
fn the_jobs_own_command_lets_an_event_pass_or_skips_it() {
    let mut a = App::new(event_job(EventKind::PullRequest, |t| {
        t.pre_run = "ok".into()
    }));
    a.tick(T0);
    let at = "2027-01-15T08:00:00Z";
    *a.hub.pulls.borrow_mut() = vec![pull(3, "ccccccc", "ann", at), pull(2, "bbbbbbb", "ann", at)];
    let now = T0 + 5 * MIN;
    a.step(now);
    assert!(
        a.engine.ready(&a.job, now).is_none(),
        "not before the command"
    );
    assert!(a.engine.to_check(&a.job, now));
    let mut here = a.here().remove(0);
    here.folder = Some(a.dir.path().into());
    let seen = RefCell::new(vec![]);
    let skipped = a.engine.check(
        &here,
        || now,
        |cmd, _, env| {
            let number = env.iter().find(|(k, _)| k == "WRAITHGRID_EVENT_NUMBER");
            seen.borrow_mut()
                .push((cmd.to_string(), number.unwrap().1.clone()));
            Err("exited with 1".into())
        },
    );
    let skipped = skipped.unwrap();
    assert_eq!(
        (skipped.result.as_str(), skipped.started_by.as_str()),
        ("skipped", "#2 opened: PR 2")
    );
    assert_eq!(*seen.borrow(), [("ok".to_string(), "2".to_string())]);
    assert!(a.engine.check(&here, || now, |_, _, _| Ok(())).is_none());
    assert_eq!(a.engine.ready(&a.job, now).unwrap().number, 3);
}

// ---- webhook --------------------------------------------------------------------------------

fn sign(secret: &str, body: &str) -> String {
    use hmac::{Hmac, KeyInit, Mac};
    let mut m = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    m.update(body.as_bytes());
    let sum = m.finalize().into_bytes();
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

fn post(address: &str, secret: &str, id: &str, body: &str) -> u16 {
    let rest = address.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    let mut s = std::net::TcpStream::connect(host).unwrap();
    write!(
        s,
        "POST /{path} HTTP/1.1\r\nHost: {host}\r\nX-GitHub-Delivery: {id}\r\nX-Hub-Signature-256: sha256={}\r\nContent-Length: {}\r\n\r\n{body}",
        sign(secret, body),
        body.len()
    )
    .unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out.split(' ').nth(1).unwrap_or("0").parse().unwrap()
}

#[test]
fn a_webhook_call_starts_one_run_also_after_a_restart_and_a_wrong_secret_none() {
    let mut a = App::new(event_job(EventKind::Webhook, |_| {}));
    a.step(T0);
    let hook = a.engine.hook("j-1").unwrap();
    assert!(hook.address.starts_with("http://127.0.0.1:"));
    assert!(a.engine.status(&a.job, T0).watching);
    assert_eq!(post(&hook.address, &hook.secret, "d1", "{\"a\":1}"), 202);
    assert_eq!(
        post(&hook.address, &hook.secret, "d1", "{\"a\":1}"),
        200,
        "again"
    );
    assert_eq!(post(&hook.address, "guess", "d2", "PRIVATE BODY"), 401);
    let log = a.log.lock().unwrap().join("\n");
    assert_eq!(log, "webhook: refused a call to job j-1: wrong signature");
    assert_eq!(
        a.engine.status(&a.job, T0).refused.unwrap().1,
        "wrong signature"
    );

    // Accepted, then the app closes before the run.
    a.restart();
    let saved = std::fs::read_to_string(file(a.dir.path())).unwrap();
    assert!(!saved.contains("PRIVATE BODY"));
    a.step(T0 + MIN);
    assert_eq!(
        a.engine.hook("j-1").unwrap(),
        hook,
        "same address and secret"
    );
    let e = a.engine.ready(&a.job, T0 + MIN).unwrap();
    assert_eq!(e.body, "{\"a\":1}");
    assert!(a.engine.take("j-1", &e.key, T0 + MIN));
    a.engine.started("j-1", true);
    assert!(a.engine.ready(&a.job, T0 + 90 * MIN).is_none());

    let new = a.engine.new_secret("j-1").unwrap();
    assert_ne!(new.secret, hook.secret);
    // The listener of the engine before may still hold the port for a moment.
    a.step(T0 + 2 * MIN);
    a.job.enabled = false;
    a.step(T0 + 3 * MIN);
    assert!(!a.engine.status(&a.job, T0).watching);
}

#[cfg(unix)]
#[test]
fn the_file_with_the_secrets_is_the_users_alone() {
    use std::os::unix::fs::PermissionsExt;
    let a = App::new(event_job(EventKind::Webhook, |_| {}));
    a.engine.hook("j-1").unwrap();
    let mode = std::fs::metadata(file(a.dir.path()))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

// ---- starting the run -----------------------------------------------------------------------

fn ctx<'a>(job: &ScheduledJob) -> RunContext<'a> {
    let _ = job;
    RunContext {
        now: T0,
        project_exists: true,
        account: Some(AccountRef {
            id: "a",
            name: "work",
        }),
        last_pane_status: None,
        at_limit: false,
        auto_switch_off: false,
        switch_to: Some(AccountRef {
            id: "b",
            name: "home",
        }),
    }
}

/// #29, #78: the job's account can change and be switched at the limit, as for a timed job;
/// neither makes it look at old events again.
#[test]
fn accounts_switch_as_for_any_job() {
    let mut a = App::new(event_job(EventKind::PullRequest, |_| {}));
    a.tick(T0);
    a.job.account_id = "b".into();
    a.job.at_limit = "switch".into();
    a.hub
        .pulls
        .borrow_mut()
        .push(pull(2, "bbbbbbb", "ann", "2027-01-15T08:00:00Z"));
    a.tick(T0 + 5 * MIN);
    assert_eq!(a.ran.len(), 1, "another account is no reason to start over");

    a.job.account_id = "a".into();
    let full = RunContext {
        at_limit: true,
        ..ctx(&a.job)
    };
    assert_eq!(
        start_run(&a.job, &full),
        RunStart::NewChat {
            account_id: "b".into(),
            note: "as home".into()
        }
    );
}

#[test]
fn an_event_waits_for_the_limit_and_for_a_chat_that_still_works() {
    let mut j = event_job(EventKind::PullRequest, |_| {});
    j.runs = vec![wraithgrid_schedule::running(T0 - 1, "p-1", "")];
    let busy = |s| RunContext {
        last_pane_status: Some(s),
        ..ctx(&j)
    };
    let starts = |j: &ScheduledJob, c: &RunContext| !matches!(start_run(j, c), RunStart::Record(_));
    assert!(!starts(&j, &busy("running")));
    // A plan nobody approved yet doesn't stop the next event's own chat.
    assert!(starts(&j, &busy("approval")));
    let same_chat = ScheduledJob {
        target: ScheduleTarget::Chat {
            pane_id: "p-1".into(),
        },
        ..j.clone()
    };
    assert!(!starts(&same_chat, &busy("approval")));
    // One skipped by the job's own command doesn't hide the run that still works.
    let skipped = wraithgrid_schedule::run_record(
        T0,
        wraithgrid_schedule::RunResult::Skipped,
        None,
        "check before the run",
    );
    let after = wraithgrid_schedule::with_run(j.clone(), skipped);
    assert!(!starts(&after, &busy("running")));

    // The wait is said once, whatever comes after it.
    let wait = wraithgrid_schedule::run_record(
        T0,
        wraithgrid_schedule::RunResult::Waiting,
        None,
        "work is at its limit",
    );
    let e = Event {
        key: "issue:7".into(),
        action: "opened".into(),
        number: 7,
        title: "t".into(),
        ..Event::default()
    };
    let j = after_event_run(j, wait.clone(), &e);
    let j = after_event_run(j, wait, &e);
    assert_eq!(j.runs.len(), 2);
    assert_eq!(j.runs[0].started_by, "#7 opened: t");
}

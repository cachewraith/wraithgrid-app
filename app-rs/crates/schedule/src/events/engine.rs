//! The part of the event jobs (#284) that remembers: what each job has seen, the events that
//! still wait for their run, the runs of the last hour, the webhook's secret and deliveries.
//! It is one file, `schedule-events.json` (0600, it holds the secrets), apart from the config:
//! 2.19 keeps the jobs and never touches it. An event is written as taken before its run
//! starts, so a crash in between loses that one run (and says so) but never repeats one.
//! `step` and `check` block (gh, the pre-run command): call them off the UI thread. The rest is
//! quick, and never waits for those.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use wraithgrid_i18n::t;

use serde::{Deserialize, Serialize};
use wraithgrid_core::config::{ScheduleRun, ScheduleWhen, ScheduledJob};
use wraithgrid_core::event_job::{EventKind, EventTrigger};
use wraithgrid_core::store::write_file_atomic;
use wraithgrid_git::{GitRunner, Polled, RepoEvent};

use super::event::Event;
use super::seen::Seen;
use super::webhook::{self, Call, Hook, Receiver, Server, Taken};
use crate::runs::{run_record, RunResult};

/// Events of one job that may wait for their run. More stay unseen on GitHub until there is
/// room; a webhook's sender is told to try later.
pub const QUEUE_MAX: usize = 50;
const DELIVERIES_MAX: usize = 1000;
/// A webhook job's `asks`.
const WEBHOOK: &str = "webhook";
const HOUR_MS: i64 = 60 * 60_000;
/// A check that failed just before the first look may show only after it.
const CHECK_LAG_MS: i64 = 2 * 60_000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct JobState {
    /// What the job asks for ([`asks`]): with a change it starts over with a first look.
    asks: String,
    /// The repository it was last looked for in (the project's own can change).
    repo: String,
    seen: Seen,
    pending: VecDeque<Event>,
    /// Taken for a run that has not said yet that it started.
    starting: Option<(Event, i64)>,
    /// When the runs of the last hour started.
    starts: Vec<i64>,
    last_look: i64,
    fails: u32,
    error: String,
    note: String,
    secret: String,
    deliveries: VecDeque<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    port: u16,
    jobs: BTreeMap<String, JobState>,
}

/// What only this run of the app knows.
#[derive(Default)]
struct Now {
    /// Webhook jobs that take calls.
    listening: HashSet<String>,
    /// Pre-run commands that run.
    checking: HashSet<String>,
    /// Not before: the job's account is at its limit.
    hold: HashMap<String, i64>,
    refused: HashMap<String, (i64, &'static str)>,
    hook_error: String,
    /// Runs to record that a crash left without a word.
    interrupted: Vec<(String, ScheduleRun)>,
}

pub struct Engine {
    file: PathBuf,
    saved: Mutex<Saved>,
    now: Mutex<Now>,
    /// Held while the file is written, so an older state never lands on a newer one.
    writing: Mutex<()>,
    server: Mutex<Option<Server>>,
    log: Box<dyn Fn(&str) + Send + Sync>,
}

/// The programs GitHub is asked with, and where to run gh for a job without a folder.
pub struct Tools<'a> {
    pub git: &'a dyn GitRunner,
    pub gh: &'a dyn GitRunner,
    pub home: &'a Path,
}

/// A job and its project's folder on this computer, if it has one.
#[derive(Clone, Debug)]
pub struct JobHere {
    pub job: ScheduledJob,
    pub folder: Option<PathBuf>,
}

/// What the Scheduled page says about a job that waits for events.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobStatus {
    /// Its first look was taken (a webhook: it listens).
    pub watching: bool,
    pub waiting: usize,
    /// The hour's runs are used up until then.
    pub full_until: Option<i64>,
    pub error: String,
    pub note: String,
    /// The last call refused: when and why.
    pub refused: Option<(i64, &'static str)>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn trigger(job: &ScheduledJob) -> Option<&EventTrigger> {
    match &job.when {
        ScheduleWhen::Event(t) => Some(t),
        _ => None,
    }
}

/// A run's record that names its event.
fn record(at: i64, result: RunResult, note: impl Into<String>, e: &Event) -> ScheduleRun {
    ScheduleRun {
        started_by: e.cause(),
        ..run_record(at, result, None, note)
    }
}

fn iso_ms(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at).map_or(0, |t| t.timestamp_millis())
}

/// How new an event is, for [`Seen`].
fn order(e: &RepoEvent) -> u64 {
    match e.order {
        0 => iso_ms(&e.at).max(0) as u64,
        n => n,
    }
}

impl JobState {
    /// When the next run may start: now (None), or when the oldest of the hour's is an hour old.
    fn full_until(&self, per_hour: i64, now: i64) -> Option<i64> {
        let mut last: Vec<i64> = self
            .starts
            .iter()
            .copied()
            .filter(|t| *t > now - HOUR_MS && *t <= now)
            .collect();
        last.sort_unstable();
        let over = last.len().checked_sub(per_hour.max(1) as usize)?;
        last.get(over).map(|t| t + HOUR_MS)
    }

    /// GitHub is asked again: every so many minutes, less often while it fails.
    fn due(&self, every: i64, now: i64) -> bool {
        let every = every.max(1) * 60_000;
        let wait = (every << self.fails.min(6)).min(every.max(HOUR_MS));
        self.last_look == 0 || now < self.last_look || now - self.last_look >= wait
    }

    /// Back to a job that has seen nothing; its secret, deliveries and hour stay.
    fn start_over(&mut self) {
        self.seen = Seen::default();
        self.pending.clear();
        self.last_look = 0;
        self.fails = 0;
        self.error.clear();
        self.note.clear();
    }
}

impl Engine {
    /// `jobs`: the config's. What is kept for jobs that are gone goes.
    pub fn open(
        file: PathBuf,
        jobs: &[ScheduledJob],
        now: i64,
        log: Box<dyn Fn(&str) + Send + Sync>,
    ) -> Arc<Engine> {
        let mut saved = match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str::<Saved>(&text).unwrap_or_else(|e| {
                log(&format!("scheduled events: unreadable, starting over: {e}"));
                let _ = std::fs::rename(&file, file.with_extension("bad.json"));
                Saved::default()
            }),
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log(&format!("scheduled events: could not read them: {e}"));
                }
                Saved::default()
            }
        };
        saved.jobs.retain(|id, _| jobs.iter().any(|j| &j.id == id));
        let mut interrupted = vec![];
        for (id, s) in &mut saved.jobs {
            let Some((e, at)) = s.starting.take() else {
                continue;
            };
            // Its run may have been saved after all.
            let known = jobs
                .iter()
                .any(|j| &j.id == id && j.runs.iter().any(|r| r.at >= at));
            if !known {
                let note = "Wraithgrid closed as it started";
                interrupted.push((id.clone(), record(now, RunResult::Failed, note, &e)));
            }
        }
        Arc::new(Engine {
            file,
            saved: Mutex::new(saved),
            now: Mutex::new(Now {
                interrupted,
                ..Now::default()
            }),
            writing: Mutex::default(),
            server: Mutex::default(),
            log,
        })
    }

    fn save(&self) -> std::io::Result<()> {
        let _writing = lock(&self.writing);
        let text = serde_json::to_string(&*lock(&self.saved))?;
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_file_atomic(&self.file, &text)
    }

    fn save_or_log(&self) {
        if let Err(e) = self.save() {
            (self.log)(&format!("scheduled events: could not save them: {e}"));
        }
    }

    /// Looks at GitHub for the jobs whose time it is, and listens for webhooks while a job
    /// wants them. Gives runs to record that never got a chat. Blocks.
    pub fn step(
        self: &Arc<Self>,
        jobs: &[JobHere],
        tools: &Tools,
        now: i64,
    ) -> Vec<(String, ScheduleRun)> {
        self.sync(jobs);
        for here in jobs.iter().filter(|h| h.job.enabled) {
            if let Some(t) = trigger(&here.job).filter(|t| t.on != EventKind::Webhook) {
                self.look(here, t, tools, now);
                self.read_report(here, tools);
            }
        }
        std::mem::take(&mut lock(&self.now).interrupted)
    }

    /// Jobs switched off start over when they come back; webhook jobs get a secret, and the
    /// listener runs while there is one.
    fn sync(self: &Arc<Self>, jobs: &[JobHere]) {
        let mut listening = HashSet::new();
        let mut changed = false;
        {
            let mut saved = lock(&self.saved);
            for here in jobs {
                let Some(t) = trigger(&here.job) else {
                    continue;
                };
                let id = &here.job.id;
                if !here.job.enabled {
                    if let Some(s) = saved.jobs.get_mut(id) {
                        if s.seen.started || !s.pending.is_empty() {
                            s.start_over();
                            changed = true;
                        }
                    }
                    continue;
                }
                if t.on != EventKind::Webhook {
                    continue;
                }
                let s = saved.jobs.entry(id.clone()).or_default();
                // It waited for something else before.
                if s.asks != WEBHOOK {
                    s.start_over();
                    s.asks = WEBHOOK.into();
                    changed = true;
                }
                listening.insert(id.clone());
            }
        }
        if changed {
            self.save_or_log();
        }
        let wanted = !listening.is_empty();
        for id in &listening {
            if let Err(e) = self.hook(id) {
                lock(&self.now).hook_error = e;
            }
        }
        lock(&self.now).listening = listening;
        let mut server = lock(&self.server);
        if !wanted {
            *server = None;
            return;
        }
        if server.is_some() {
            return;
        }
        let port = lock(&self.saved).port;
        if port == 0 {
            return;
        }
        let error = match Server::start(port, Arc::new(Door(Arc::downgrade(self)))) {
            Ok(s) => {
                *server = Some(s);
                String::new()
            }
            Err(e) => t!("Can't listen on port {port}: {e}", port = port, e = e),
        };
        let mut now = lock(&self.now);
        if !error.is_empty() && now.hook_error != error {
            (self.log)(&format!("webhook: {error}"));
        }
        now.hook_error = error;
    }

    /// One job's look at GitHub, when it is due.
    fn look(&self, here: &JobHere, t: &EventTrigger, tools: &Tools, now: i64) {
        let id = &here.job.id;
        let room = {
            let mut saved = lock(&self.saved);
            let s = saved.jobs.entry(id.clone()).or_default();
            let asks = asks(&here.job, t);
            if s.asks != asks {
                // Now, not at the next look: what waits isn't for the job as it is.
                s.start_over();
                s.asks = asks;
            }
            if !s.due(t.every, now) {
                return;
            }
            QUEUE_MAX.saturating_sub(s.pending.len())
        };
        if room == 0 {
            return;
        }
        let found = self.find(here, t, tools, room);
        let mut saved = lock(&self.saved);
        let s = saved.jobs.entry(id.clone()).or_default();
        s.last_look = now;
        match found {
            Err(e) => {
                s.fails = s.fails.saturating_add(1);
                s.error = e;
            }
            Ok(found) => {
                s.fails = 0;
                s.error.clear();
                if s.repo != found.repo {
                    s.start_over();
                    s.last_look = now;
                    s.repo = found.repo;
                }
                s.seen = found.seen;
                for mut e in found.events {
                    e.seen_at = now;
                    s.pending.push_back(e);
                }
                if let Some(note) = found.note {
                    s.note = note;
                }
            }
        }
        drop(saved);
        self.save_or_log();
    }

    /// Asks GitHub and says what is new, changing nothing: an error anywhere leaves it all for
    /// the next look.
    fn find(
        &self,
        here: &JobHere,
        t: &EventTrigger,
        tools: &Tools,
        room: usize,
    ) -> Result<Found, String> {
        let cwd = here.folder.as_deref().filter(|f| f.is_dir());
        let repo = if !t.repo.is_empty() {
            t.repo.clone()
        } else if let Some(cwd) = cwd {
            wraithgrid_git::repo_of_folder(tools.git, cwd)?
        } else {
            return Err(
                t!("Set the repository: the project has no folder on this computer.").into(),
            );
        };
        let cwd = cwd.unwrap_or(tools.home);
        let mut seen = lock(&self.saved)
            .jobs
            .get(&here.job.id)
            .filter(|s| s.repo == repo)
            .map(|s| s.seen.clone())
            .unwrap_or_default();
        let since = seen.since.clone();
        let gh = tools.gh;
        let polled = match t.on {
            EventKind::PullRequest => wraithgrid_git::poll_pulls(gh, cwd, &repo, &since),
            EventKind::Issue if t.label.is_empty() => {
                wraithgrid_git::poll_issues(gh, cwd, &repo, &since)
            }
            EventKind::Issue => wraithgrid_git::poll_labelled(gh, cwd, &repo, &since),
            EventKind::CheckFailed => {
                wraithgrid_git::poll_checks(gh, cwd, &repo, &t.branch, &since)
            }
            EventKind::Webhook => return Err(t!("Nothing to look at.").into()),
        }?;
        let Polled {
            events,
            newest,
            cut,
        } = polled;
        if !seen.started {
            let high = match t.on {
                EventKind::CheckFailed => (iso_ms(&newest) - CHECK_LAG_MS).max(0) as u64,
                _ => events.iter().map(order).max().unwrap_or(0),
            };
            seen.start(events.iter().rev().map(|e| (e.key.clone(), order(e))), high);
            seen.since = newest;
            return Ok(Found {
                repo,
                seen,
                events: vec![],
                note: None,
            });
        }
        let mut note = cut.then(|| t!("More happened than can be caught up on.").to_string());
        let mut out = vec![];
        let mut all = true;
        // Issue and minute of the labels that count.
        let mut labelled: HashSet<(u64, i64)> = HashSet::new();
        let mut can_write: HashMap<String, bool> = HashMap::new();
        // Oldest first, so runs start in the order things happened.
        for mut e in events.into_iter().rev() {
            seen.refresh(&e.key, order(&e));
            if !super::matches(t, &e) || !seen.is_new(&e.key, &e.group, order(&e)) {
                continue;
            }
            // An issue opened with two of the job's labels is one thing that happened.
            let at = iso_ms(&e.at);
            if e.action == "labelled" && labelled.contains(&(e.number, at / 60_000)) {
                seen.mark(e.key.clone(), order(&e));
                continue;
            }
            if out.len() >= room {
                all = false;
                break;
            }
            // Whose doing it is: who set the label, who wrote the pull request or issue.
            let who = if e.action == "labelled" {
                &e.actor
            } else {
                &e.author
            };
            let trusted = t.anyone
                || e.own_branch
                || match can_write.get(who) {
                    Some(yes) => *yes,
                    None => {
                        let yes = wraithgrid_git::has_write(gh, cwd, &repo, who)?;
                        can_write.insert(who.clone(), yes);
                        yes
                    }
                };
            if seen.knows_group(&e.group) {
                e.action = "updated".into();
            }
            seen.mark(e.key.clone(), order(&e));
            if trusted {
                labelled.extend([(e.number, at / 60_000), (e.number, at / 60_000 + 1)]);
                out.push(Event::of(e, &repo, 0));
            } else {
                let who = if who.is_empty() { "someone" } else { who };
                note = Some(t!(
                    "#{number} left out: {who} has no write access to {repo}.",
                    number = e.number,
                    who = who,
                    repo = repo
                ));
            }
        }
        if all {
            seen.since = newest;
        }
        Ok(Found {
            repo,
            seen,
            events: out,
            note,
        })
    }

    /// The failed check that is next gets its report, with the log.
    fn read_report(&self, here: &JobHere, tools: &Tools) {
        let id = &here.job.id;
        let front = |saved: &Saved| {
            let e = saved.jobs.get(id)?.pending.front()?.clone();
            (e.action == "failed" && e.report.is_empty()).then_some(e)
        };
        let Some(e) = front(&lock(&self.saved)) else {
            return;
        };
        let report = wraithgrid_git::failed_check_text(
            tools.gh,
            tools.home,
            &e.repo,
            &e.about(),
            &e.check,
            &e.check_link,
        );
        {
            let mut saved = lock(&self.saved);
            let s = saved.jobs.get_mut(id).and_then(|s| s.pending.front_mut());
            if let Some(f) = s.filter(|f| f.key == e.key) {
                f.report = report;
            }
        }
        self.save_or_log();
    }

    /// The event the job may start a run for now.
    pub fn ready(&self, job: &ScheduledJob, now: i64) -> Option<Event> {
        let t = trigger(job)?;
        let e = self.next(job, now)?;
        let read = e.action != "failed" || !e.report.is_empty();
        (read && (t.pre_run.is_empty() || e.checked)).then_some(e)
    }

    /// The event whose pre-run command is to run now.
    pub fn to_check(&self, job: &ScheduledJob, now: i64) -> bool {
        trigger(job).is_some_and(|t| !t.pre_run.is_empty())
            && !lock(&self.now).checking.contains(&job.id)
            && self.next(job, now).is_some_and(|e| !e.checked)
    }

    /// The event that is next, whether or not its report and the job's own command are done.
    pub fn next(&self, job: &ScheduledJob, now: i64) -> Option<Event> {
        let t = trigger(job).filter(|_| job.enabled)?;
        if lock(&self.now).hold.get(&job.id).is_some_and(|h| now < *h) {
            return None;
        }
        let saved = lock(&self.saved);
        let s = saved.jobs.get(&job.id)?;
        // What came in for other filters isn't for the job as it is now.
        if s.asks != asks(job, t) || s.full_until(t.per_hour, now).is_some() {
            return None;
        }
        s.pending.front().cloned()
    }

    /// Runs the job's own command for the event that is next: `run` gets the line, the folder and
    /// the event's values as environment. Some: it failed, record this skipped run. Blocks.
    pub fn check(
        &self,
        here: &JobHere,
        now: impl Fn() -> i64,
        run: impl Fn(&str, &Path, &[(String, String)]) -> Result<(), String>,
    ) -> Option<ScheduleRun> {
        let id = &here.job.id;
        let t = trigger(&here.job)?;
        if !self.to_check(&here.job, now()) || !lock(&self.now).checking.insert(id.clone()) {
            return None;
        }
        let e = self.next(&here.job, now());
        let result = e.as_ref().map(|e| match &here.folder {
            Some(dir) => run(&t.pre_run, dir, &e.env(cfg!(windows))),
            None => Err(t!("the project has no folder on this computer to run it in").into()),
        });
        lock(&self.now).checking.remove(id);
        let (e, result) = (e?, result?);
        {
            let mut saved = lock(&self.saved);
            // Still the next one: the job may have been switched off meanwhile.
            let s = saved.jobs.get_mut(id)?;
            let front = s.pending.front_mut().filter(|f| f.key == e.key)?;
            if result.is_ok() {
                front.checked = true;
            } else {
                s.pending.pop_front();
            }
        }
        self.save_or_log();
        let why = result.err()?;
        let note: String = t!("check before the run: {why}", why = why)
            .chars()
            .take(200)
            .collect();
        Some(record(now(), RunResult::Skipped, note, &e))
    }

    /// The event is used up: its run starts now. False: it isn't next any more, or that could
    /// not be written down, and then no run may start.
    pub fn take(&self, job: &str, key: &str, now: i64) -> bool {
        let starts = {
            let mut saved = lock(&self.saved);
            let Some(s) = saved.jobs.get_mut(job) else {
                return false;
            };
            if s.pending.front().is_none_or(|e| e.key != key) {
                return false;
            }
            let starts = s.starts.clone();
            let e = s.pending.pop_front().expect("checked above");
            s.starting = Some((e, now));
            s.starts.retain(|t| *t > now - HOUR_MS && *t <= now);
            s.starts.push(now);
            starts
        };
        if let Err(e) = self.save() {
            (self.log)(&format!("scheduled events: no run, could not save: {e}"));
            if let Some(s) = lock(&self.saved).jobs.get_mut(job) {
                s.pending.extend(s.starting.take().map(|(e, _)| e));
                s.pending.rotate_right(1);
                s.starts = starts;
            }
            return false;
        }
        true
    }

    /// The run's record is in the config. `ran`: false when no chat started after all, which
    /// doesn't count for the hour.
    pub fn started(&self, job: &str, ran: bool) {
        if let Some(s) = lock(&self.saved).jobs.get_mut(job) {
            s.starting = None;
            if !ran {
                s.starts.pop();
            }
        }
    }

    /// The account is at its limit: the job's events wait until then.
    pub fn hold(&self, job: &str, until: i64) {
        lock(&self.now).hold.insert(job.into(), until);
    }

    pub fn status(&self, job: &ScheduledJob, now: i64) -> JobStatus {
        let Some(t) = trigger(job) else {
            return JobStatus::default();
        };
        let hook = t.on == EventKind::Webhook;
        let mut out = JobStatus::default();
        {
            let here = lock(&self.now);
            out.refused = here.refused.get(&job.id).copied();
            if hook {
                out.watching = here.listening.contains(&job.id) && here.hook_error.is_empty();
                out.error = here.hook_error.clone();
            }
        }
        if let Some(s) = lock(&self.saved).jobs.get(&job.id) {
            out.waiting = s.pending.len();
            out.full_until = s.full_until(t.per_hour, now);
            if !hook {
                out.watching = s.seen.started;
                out.error = s.error.clone();
                out.note = s.note.clone();
            }
        }
        out
    }

    /// The job's address and secret, made the first time. Blocks a moment (a port is tried).
    pub fn hook(&self, job: &str) -> Result<Hook, String> {
        let (port, secret) = {
            let saved = lock(&self.saved);
            let secret = saved.jobs.get(job).map(|s| s.secret.clone());
            (saved.port, secret.unwrap_or_default())
        };
        if port != 0 && !secret.is_empty() {
            return Ok(Hook {
                address: webhook::address(port, job),
                secret,
            });
        }
        let port = match port {
            0 => webhook::free_port().ok_or(t!("No free port for the webhook."))?,
            p => p,
        };
        let secret = match secret.is_empty() {
            true => webhook::new_secret()?,
            false => secret,
        };
        {
            let mut saved = lock(&self.saved);
            saved.port = port;
            saved.jobs.entry(job.into()).or_default().secret = secret.clone();
        }
        self.save_or_log();
        Ok(Hook {
            address: webhook::address(port, job),
            secret,
        })
    }

    /// A new secret; calls signed with the old one are refused from now on.
    pub fn new_secret(&self, job: &str) -> Result<Hook, String> {
        if let Some(s) = lock(&self.saved).jobs.get_mut(job) {
            s.secret.clear();
        }
        self.hook(job)
    }
}

/// One look's result, not yet in the state.
struct Found {
    repo: String,
    seen: Seen,
    events: Vec<Event>,
    note: Option<String>,
}

/// What a job looks at, and for which project. With another filter, what the old one let pass
/// by would all count as new, so the job starts over then.
fn asks(job: &ScheduledJob, t: &EventTrigger) -> String {
    if t.on == EventKind::Webhook {
        return WEBHOOK.into();
    }
    [
        t.on.as_str(),
        &job.ws_id,
        &t.repo,
        &t.branch,
        &t.author,
        &t.label,
        &t.check,
    ]
    .join("\n")
}

/// The listener's way in. Weak: the engine owns the listener.
struct Door(Weak<Engine>);

impl Receiver for Door {
    fn secret(&self, job: &str) -> Option<String> {
        let engine = self.0.upgrade()?;
        if !lock(&engine.now).listening.contains(job) {
            return None;
        }
        let saved = lock(&engine.saved);
        let secret = saved.jobs.get(job)?.secret.clone();
        (!secret.is_empty()).then_some(secret)
    }

    fn take(&self, job: &str, call: Call) -> Taken {
        let Some(engine) = self.0.upgrade() else {
            return Taken::Failed;
        };
        let e = Event::webhook(&call.delivery, &call.name, &call.body, wall_ms());
        {
            let mut saved = lock(&engine.saved);
            let Some(s) = saved.jobs.get_mut(job) else {
                return Taken::Failed;
            };
            if s.deliveries.contains(&call.delivery) {
                return Taken::Again;
            }
            if s.pending.len() >= QUEUE_MAX {
                return Taken::Full;
            }
            s.pending.push_back(e);
            s.deliveries.push_back(call.delivery.clone());
            if s.deliveries.len() > DELIVERIES_MAX {
                s.deliveries.pop_front();
            }
        }
        // Only what is on disk is accepted: it then runs even if the app closes now.
        if let Err(e) = engine.save() {
            (engine.log)(&format!("webhook: could not save a call: {e}"));
            if let Some(s) = lock(&engine.saved).jobs.get_mut(job) {
                s.pending.retain(|p| p.key != call.delivery);
                s.deliveries.retain(|d| *d != call.delivery);
            }
            return Taken::Failed;
        }
        Taken::Yes
    }

    fn refused(&self, job: Option<&str>, why: &'static str) {
        let Some(engine) = self.0.upgrade() else {
            return;
        };
        // Nothing the caller sent is in here: no body, no headers, no path.
        (engine.log)(&match job {
            Some(id) => format!("webhook: refused a call to job {id}: {why}"),
            None => format!("webhook: refused a call: {why}"),
        });
        if let Some(id) = job {
            lock(&engine.now)
                .refused
                .insert(id.into(), (wall_ms(), why));
        }
    }
}

fn wall_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

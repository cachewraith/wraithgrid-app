//! Jobs that start when something happens (#284) on the window side: every few seconds the
//! schedule crate's `events::Engine` looks (off the UI thread) and says which event is next;
//! here it gets its chat, as a timed job's run does. In the tray the same goes on without a
//! window, which comes back when a run is to start.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use wraithgrid_i18n::t;

use gpui_kit::*;
use wraithgrid_core::config::{ScheduleRun, ScheduleTarget, ScheduleWhen, ScheduledJob};
use wraithgrid_core::paths::{current_user_data_dir, home_dir, resolve_user_path};
use wraithgrid_core::types::ChatMode;
use wraithgrid_schedule::events::{pre_run, run_prompt, Engine, Event, JobHere, Tools};
use wraithgrid_schedule::{after_event_run, last_run, reset_of, with_run, RunStart};
use wraithgrid_schedule::{RESET_GRACE_MS, SETTLE_AFTER_MS, WAIT_RETRY_MS};

use super::Shell;

const TICK: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct Events {
    engine: Option<Arc<Engine>>,
    /// A look runs; the next waits for it.
    looking: bool,
    /// The last look had jobs to look for. One more follows it, which ends the listener.
    watched: bool,
    _tick: Option<Task<()>>,
}

fn is_event(job: &ScheduledJob) -> bool {
    matches!(job.when, ScheduleWhen::Event(_))
}

/// The mode a job for events runs in: never the user's default for new chats, which may be
/// full access.
pub(super) fn event_mode(job: &ScheduledJob) -> Option<ChatMode> {
    is_event(job).then(|| job.chat_mode.unwrap_or(ChatMode::Default))
}

/// "Run now": a job for events says that nothing happened.
pub(super) fn by_hand(job: &ScheduledJob) -> ScheduledJob {
    let mut job = job.clone();
    if is_event(&job) {
        job.prompt = run_prompt(&job.prompt, None);
    }
    job
}

impl Shell {
    /// Opened when first needed: with no such job there is no file and no listener.
    pub(super) fn event_engine(&mut self) -> Arc<Engine> {
        let jobs = &self.conf.schedules;
        self.events
            .write()
            .engine
            .get_or_insert_with(|| {
                Engine::open(
                    current_user_data_dir().join("schedule-events.json"),
                    jobs,
                    wraithgrid_usage::now_ms(),
                    Box::new(|line| eprintln!("[wraithgrid] {line}")),
                )
            })
            .clone()
    }

    /// While a window is open: looks, and starts what is next in it.
    pub(super) fn start_events(&mut self, cx: &mut Context<Self>) {
        if self.blocked.is_some() {
            return;
        }
        let this = self.lead();
        self.events.write()._tick = Some(cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(TICK).await;
            // Without a window the tray looks (`event_wants_window`).
            let _ = this.update_in(cx, |this, window, cx| {
                if *this.leaving.read() {
                    return;
                }
                this.look_for_events(cx);
                for job in this.event_jobs() {
                    if let Some(e) = this.next_event(&job, cx) {
                        this.run_event(&job, &e, window, cx);
                    }
                }
            });
        }));
    }

    fn event_jobs(&self) -> Vec<ScheduledJob> {
        let jobs = self.config().schedules.iter();
        jobs.filter(|j| is_event(j)).cloned().collect()
    }

    /// In the tray (no window): looks, and says whether a run is to start.
    pub(super) fn event_wants_window(&mut self, cx: &mut Context<Self>) -> bool {
        self.look_for_events(cx);
        let jobs = self.event_jobs();
        jobs.iter().any(|j| self.next_event(j, cx).is_some())
    }

    /// The job with its project's folder, when that is on this computer.
    fn job_here(&self, job: ScheduledJob) -> JobHere {
        let folder: Option<PathBuf> = self
            .config()
            .workspaces
            .iter()
            .find(|w| w.id == job.ws_id && w.machine_id.is_none())
            .and_then(|w| w.project_folder())
            .map(|f| resolve_user_path(&f, &home_dir()));
        JobHere { job, folder }
    }

    fn look_for_events(&mut self, cx: &mut Context<Self>) {
        let jobs = self.event_jobs();
        if self.events.read().looking || (jobs.is_empty() && !self.events.read().watched) {
            return;
        }
        self.events.write().looking = true;
        self.events.write().watched = !jobs.is_empty();
        let engine = self.event_engine();
        let here: Vec<JobHere> = jobs.into_iter().map(|j| self.job_here(j)).collect();
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            let looked = engine.clone();
            let runs = cx
                .background_spawn(async move {
                    let env = crate::runtime::spawn_env_now();
                    let path = env.get(if cfg!(windows) { t!("Path") } else { "PATH" });
                    let tools = Tools {
                        git: &wraithgrid_git::GitCli::default(),
                        // A failed check's log comes whole; only its end is kept.
                        gh: &wraithgrid_git::GitCli {
                            max_buffer: wraithgrid_git::LOG_BUFFER,
                            ..wraithgrid_git::gh_cli(path.cloned())
                        },
                        home: &home_dir(),
                    };
                    looked.step(&here, &tools, wraithgrid_usage::now_ms())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.events.write().looking = false;
                for (id, run) in runs {
                    this.record_event_run(&id, run, cx);
                }
                this.check_events(&engine, cx);
                if let Some(view) = &this.scheduled_view {
                    view.update(cx, |_, cx| cx.notify());
                }
            });
        })
        .detach();
    }

    /// Runs the jobs' own checks for the events that are next, each on its own.
    fn check_events(&mut self, engine: &Arc<Engine>, cx: &mut Context<Self>) {
        let now = wraithgrid_usage::now_ms();
        for job in self.event_jobs() {
            // Not for a run that has to wait anyway: its answer may be old by then.
            if !engine.to_check(&job, now) || self.front_event(&job, now, cx).is_none() {
                continue;
            }
            let here = self.job_here(job);
            let (engine, id) = (engine.clone(), here.job.id.clone());
            let this = self.lead();
            cx.spawn(async move |_, cx| {
                let skipped = cx
                    .background_spawn(async move {
                        let env = crate::runtime::spawn_env_now();
                        engine.check(&here, wraithgrid_usage::now_ms, |line, dir, event| {
                            pre_run::run(line, dir, &env, event, pre_run::TIME_MAX)
                        })
                    })
                    .await;
                if let Some(run) = skipped {
                    let _ = this.update(cx, |this, cx| this.record_event_run(&id, run, cx));
                }
            })
            .detach();
        }
    }

    fn record_event_run(&mut self, id: &str, run: ScheduleRun, cx: &mut Context<Self>) {
        if let Some(job) = self.config().schedules.iter().find(|j| j.id == id).cloned() {
            self.replace_job(with_run(job, run), cx);
        }
    }

    /// Nothing the job's next run must not meet: its last run just began (its chat needs a
    /// moment to show as working), or the chat it continues is in a turn, maybe the user's
    /// own with full access, which the event's text and mode must stay out of.
    fn chat_free(&self, job: &ScheduledJob, now: i64, cx: &App) -> bool {
        if last_run(job).is_some_and(|r| r.result == "running" && now - r.at < SETTLE_AFTER_MS) {
            return false;
        }
        // Which chats went on without a window isn't known yet.
        if *self.opening_host_chats.read() {
            return false;
        }
        let ScheduleTarget::Chat { pane_id } = &job.target else {
            return true;
        };
        use wraithgrid_chat::ChatStatus::{Approval, Running};
        !matches!(self.chat_states.get(pane_id), Some(Running | Approval))
            && self
                .chats
                .get(pane_id)
                .is_none_or(|v| !v.read(cx).is_busy())
    }

    /// The event the job starts a chat for now.
    fn next_event(&mut self, job: &ScheduledJob, cx: &mut Context<Self>) -> Option<Event> {
        let now = wraithgrid_usage::now_ms();
        self.front_event(job, now, cx)?;
        self.events.read().engine.as_ref()?.ready(job, now)
    }

    /// The event that is next, when nothing but its own report or check holds it back. What
    /// can't start is dealt with here: at the account's limit it waits for the reset, a gone
    /// project or account uses it up.
    fn front_event(
        &mut self,
        job: &ScheduledJob,
        now: i64,
        cx: &mut Context<Self>,
    ) -> Option<Event> {
        let engine = self.events.read().engine.clone()?;
        let e = engine.next(job, now)?;
        if !self.chat_free(job, now, cx) {
            return None;
        }
        let run = match self.job_start(job, now) {
            RunStart::Record(run) => run,
            _ => return Some(e),
        };
        match run.result.as_str() {
            // The last run still works: this event is next once it is done.
            "skipped" => {}
            "waiting" => {
                let limits = self.job_limits(&job.account_id);
                let reset = reset_of(job, limits.as_ref(), now);
                engine.hold(
                    &job.id,
                    reset.map_or(now + WAIT_RETRY_MS, |r| r + RESET_GRACE_MS),
                );
                self.replace_job(after_event_run(job.clone(), run, &e), cx);
            }
            _ => {
                if engine.take(&job.id, &e.key, now) {
                    engine.started(&job.id, false);
                    self.replace_job(after_event_run(job.clone(), run, &e), cx);
                }
            }
        }
        None
    }

    /// The event's run: written down as taken first, so it can't start twice.
    fn run_event(
        &mut self,
        job: &ScheduledJob,
        e: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let engine = self.event_engine();
        let now = wraithgrid_usage::now_ms();
        if !engine.take(&job.id, &e.key, now) {
            return;
        }
        let asked = ScheduledJob {
            prompt: run_prompt(&job.prompt, Some(e)),
            ..job.clone()
        };
        let run = self.start_job(&asked, now, window, cx);
        self.mark_live(&job.id, &run);
        let ran = run.result == "running";
        self.replace_job(after_event_run(job.clone(), run, e), cx);
        // Now, not in a moment: a crash after this must find the run, not "closed as it started".
        self.flush();
        engine.started(&job.id, ran);
    }
}

#[cfg(test)]
mod tests {
    use super::{by_hand, event_mode};
    use wraithgrid_core::config::{ScheduleTarget, ScheduleWhen, ScheduledJob};
    use wraithgrid_core::event_job::{EventKind, EventTrigger};
    use wraithgrid_core::types::ChatMode;

    fn job(when: ScheduleWhen) -> ScheduledJob {
        ScheduledJob {
            id: "j".into(),
            ws_id: "w".into(),
            account_id: "a".into(),
            prompt: "Review {title}".into(),
            model: None,
            effort: None,
            chat_mode: None,
            when,
            target: ScheduleTarget::New,
            at_limit: "wait".into(),
            enabled: true,
            one_shot: false,
            next_at: None,
            runs: vec![],
        }
    }

    #[test]
    fn an_event_never_runs_in_the_default_mode_for_new_chats() {
        let t = EventTrigger::new(EventKind::Issue);
        let mut event = job(ScheduleWhen::Event(Box::new(t)));
        assert_eq!(event_mode(&event), Some(ChatMode::Default));
        event.chat_mode = Some(ChatMode::Plan);
        assert_eq!(event_mode(&event), Some(ChatMode::Plan));
        let timed = job(ScheduleWhen::Once {
            at: "2026-12-24T10:00".into(),
        });
        assert_eq!(event_mode(&timed), None);
        assert_eq!(by_hand(&timed).prompt, "Review {title}");
        assert!(by_hand(&event).prompt.starts_with("Review (none)"));
    }
}

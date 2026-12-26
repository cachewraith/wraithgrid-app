//! Jobs that start when something happens (#284): a pull request, a failed check, an issue, or
//! a call to a local webhook. GitHub is asked at an interval through the user's own `gh`
//! (`wraithgrid_git`'s events); [`webhook`] listens on 127.0.0.1 only. [`Engine`] keeps what was
//! seen and what still waits in a file of its own, written before a run starts: each event
//! starts one run, also after the app was closed, and never two.

mod engine;
mod event;
pub mod pre_run;
mod seen;
mod webhook;

use wraithgrid_core::event_job::{EventKind, EventTrigger};
use wraithgrid_i18n::t;

pub use engine::{Engine, JobHere, JobStatus, Tools, QUEUE_MAX};
pub use event::{prompt_problem, run_prompt, Event};
pub use webhook::{Hook, BODY_MAX};

/// "pull request opened or updated in o/r", "issue labelled ai".
pub fn describe(t: &EventTrigger) -> String {
    let what = match t.on {
        EventKind::PullRequest => t!("pull request opened or updated").to_string(),
        EventKind::CheckFailed if t.check.is_empty() => t!("check failed").into(),
        EventKind::CheckFailed => t!("check {name} failed", name = t.check),
        EventKind::Issue if t.label.is_empty() => t!("issue opened").into(),
        EventKind::Issue => t!("issue labelled {name}", name = t.label),
        EventKind::Webhook => return t!("webhook called").into(),
    };
    if t.repo.is_empty() {
        what
    } else {
        t!("{what} in {repo}", what = what, repo = t.repo)
    }
}

/// One of a comma-separated filter's entries fits; an empty filter lets everything through.
fn any_of(filter: &str, ok: impl Fn(&str) -> bool) -> bool {
    let mut entries = filter
        .split(',')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .peekable();
    entries.peek().is_none() || entries.any(ok)
}

/// Whether the event passes the job's filters.
fn matches(t: &EventTrigger, e: &wraithgrid_git::RepoEvent) -> bool {
    let branch = match t.on {
        EventKind::PullRequest => &e.base,
        _ => &e.branch,
    };
    let glob = wraithgrid_git::glob_match;
    (t.on == EventKind::Issue || any_of(&t.branch, |b| glob(b, branch)))
        && any_of(&t.author, |a| {
            a.trim_start_matches('@').eq_ignore_ascii_case(&e.author)
        })
        && (t.on == EventKind::CheckFailed
            || any_of(&t.label, |l| {
                e.labels
                    .iter()
                    .any(|x| x.to_lowercase() == l.to_lowercase())
            }))
        && (t.on != EventKind::CheckFailed || any_of(&t.check, |c| glob(c, &e.check)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wraithgrid_git::RepoEvent;

    #[test]
    fn filters() {
        let e = RepoEvent {
            branch: "fix/login".into(),
            base: "main".into(),
            author: "Ann".into(),
            labels: vec!["AI".into(), "bug".into()],
            check: "build (ubuntu)".into(),
            ..RepoEvent::default()
        };
        let mut pr = EventTrigger::new(EventKind::PullRequest);
        assert!(matches(&pr, &e));
        pr.branch = "main, release/*".into();
        pr.author = "bo, @ann".into();
        pr.label = "ai".into();
        assert!(matches(&pr, &e));
        pr.label = "docs".into();
        assert!(!matches(&pr, &e));
        let mut check = EventTrigger::new(EventKind::CheckFailed);
        check.branch = "main".into();
        assert!(!matches(&check, &e));
        check.branch = "fix/*".into();
        check.check = "lint, build*".into();
        assert!(matches(&check, &e));
        check.check = "lint".into();
        assert!(!matches(&check, &e));
        let mut issue = EventTrigger::new(EventKind::Issue);
        issue.author = "bo".into();
        assert!(!matches(&issue, &e));
        // Only commas and spaces is no filter, as the form shows it.
        issue.author = " , ".into();
        assert!(matches(&issue, &e));
    }

    #[test]
    fn words() {
        let mut t = EventTrigger::new(EventKind::Issue);
        assert_eq!(describe(&t), "issue opened");
        t.label = "ai".into();
        t.repo = "o/r".into();
        assert_eq!(describe(&t), "issue labelled ai in o/r");
    }
}

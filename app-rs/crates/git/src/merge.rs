//! Finishing a pull request from the app (#274): what GitHub says about merging it (and its
//! review threads, in the same query), why Merge is off, and the gh commands for ready, close,
//! reopen and merge. A merge is for the head commit and the base branch the user was shown: a
//! newer push is refused by GitHub (`--match-head-commit`), a changed base here.

use std::path::Path;
use wraithgrid_i18n::t;

use serde_json::Value;

use crate::review::{gh_error, line, text, PrView};
use crate::runner::{GitError, GitRunner};
use crate::threads::{parse_threads, ReviewThread, THREAD_FIELDS};

/// Pages of 100 review threads read, at most.
const THREAD_PAGES: usize = 5;
const NAME_MAX: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    /// What it does, as in "Merge a into b with …".
    pub fn words(self) -> &'static str {
        match self {
            MergeMethod::Merge => t!("a merge commit"),
            MergeMethod::Squash => t!("a squash (one commit)"),
            MergeMethod::Rebase => "a rebase",
        }
    }

    fn flag(self) -> &'static str {
        match self {
            MergeMethod::Merge => "--merge",
            MergeMethod::Squash => "--squash",
            MergeMethod::Rebase => "--rebase",
        }
    }

    fn parse(s: &str) -> Option<MergeMethod> {
        match s {
            "MERGE" => Some(MergeMethod::Merge),
            "SQUASH" => Some(MergeMethod::Squash),
            "REBASE" => Some(MergeMethod::Rebase),
            _ => None,
        }
    }
}

/// What decides whether and how the pull request can be merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeFacts {
    /// `owner/name`, as asked.
    pub repo: String,
    pub number: u64,
    pub head: String,
    pub base: String,
    /// The commit shown: the one a merge is for.
    pub head_commit: String,
    pub open: bool,
    pub draft: bool,
    pub conflicts: bool,
    /// GitHub is still working out whether it merges cleanly.
    pub checking: bool,
    /// GitHub's `mergeStateStatus`: `CLEAN`, `BLOCKED`, `BEHIND`, `UNSTABLE` …
    pub status: String,
    /// GitHub's `reviewDecision`, or empty.
    pub review: String,
    /// Checks the base branch requires.
    pub required_failed: Vec<String>,
    pub required_running: Vec<String>,
    /// What the repository allows; the user's last one there first chosen.
    pub methods: Vec<MergeMethod>,
    pub default_method: Option<MergeMethod>,
    /// The user may write to the repository.
    pub can_write: bool,
    pub queue: bool,
    /// Merge when checks pass is on, with this method.
    pub auto: Option<MergeMethod>,
    pub can_auto: bool,
    pub can_stop_auto: bool,
    pub can_ready: bool,
    pub can_close: bool,
    pub can_reopen: bool,
}

impl PrView {
    /// The repository the pull request is in, as its page names it (a renamed one's remote may
    /// still have the old name).
    pub fn repo(&self) -> Option<&str> {
        let (repo, _) = self
            .url
            .strip_prefix("https://github.com/")?
            .split_once("/pull/")?;
        owner_name(repo).ok().map(|_| repo)
    }
}

/// What the tab reads after the pull request itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrWork {
    pub facts: MergeFacts,
    pub threads: Vec<ReviewThread>,
    /// Threads past the ones read.
    pub more_threads: usize,
}

fn work_query() -> String {
    format!(
        "query($owner:String!,$name:String!,$number:Int!,$after:String){{repository(owner:$owner,name:$name){{\
mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed viewerDefaultMergeMethod viewerPermission \
pullRequest(number:$number){{state isDraft headRefName baseRefName headRefOid mergeable mergeStateStatus reviewDecision \
isMergeQueueEnabled autoMergeRequest{{mergeMethod}} viewerCanEnableAutoMerge viewerCanDisableAutoMerge \
viewerCanUpdate viewerCanClose viewerCanReopen \
commits(last:1){{nodes{{commit{{statusCheckRollup{{contexts(first:100){{nodes{{__typename \
... on CheckRun{{name status conclusion startedAt isRequired(pullRequestNumber:$number) checkSuite{{workflowRun{{event workflow{{name}}}}}}}} \
... on StatusContext{{context state isRequired(pullRequestNumber:$number)}}}}}}}}}}}}}} \
reviewThreads(first:100,after:$after){{totalCount pageInfo{{hasNextPage endCursor}} nodes{{{THREAD_FIELDS}}}}}}}}}}}"
    )
}

/// The checks without the runs a later run of the same job replaced (same workflow and event):
/// GitHub lists both, and decides by the later one.
fn newest_runs(checks: &Value) -> Vec<&Value> {
    let key = |c: &Value| {
        let run = &c["checkSuite"]["workflowRun"];
        let part = |v: &Value| v.as_str().unwrap_or("").to_string();
        (
            part(&c["name"]),
            part(&run["workflow"]["name"]),
            part(&run["event"]),
        )
    };
    let all = checks.as_array().map(Vec::as_slice).unwrap_or(&[]);
    all.iter()
        .enumerate()
        .filter(|(i, c)| {
            let later = |(j, d): (usize, &Value)| {
                let (c_at, d_at) = (text(c, "startedAt"), text(d, "startedAt"));
                key(c) == key(d) && (d_at, j) > (c_at, *i)
            };
            // A commit status has no name here, only a context, and is listed once.
            !c["name"].is_string() || !all.iter().enumerate().any(later)
        })
        .map(|(_, c)| c)
        .collect()
}

fn parse_facts(repo: &str, number: u64, r: &Value) -> MergeFacts {
    let pr = &r["pullRequest"];
    let flag = |v: &Value, key: &str| v[key].as_bool() == Some(true);
    let (mut required_failed, mut required_running) = (vec![], vec![]);
    let checks = &pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]["nodes"];
    for c in newest_runs(checks)
        .into_iter()
        .filter(|c| flag(c, "isRequired"))
    {
        let check = crate::review::parse_check(c);
        match check.state {
            crate::review::CheckState::Fail => required_failed.push(check.name),
            crate::review::CheckState::Pending => required_running.push(check.name),
            _ => {}
        }
    }
    let methods = [
        ("mergeCommitAllowed", MergeMethod::Merge),
        ("squashMergeAllowed", MergeMethod::Squash),
        ("rebaseMergeAllowed", MergeMethod::Rebase),
    ]
    .into_iter()
    .filter(|(key, _)| flag(r, key))
    .map(|(_, m)| m)
    .collect::<Vec<_>>();
    let status = line(text(pr, "mergeStateStatus"), NAME_MAX);
    let mergeable = text(pr, "mergeable");
    MergeFacts {
        repo: repo.to_string(),
        number,
        head: line(text(pr, "headRefName"), NAME_MAX),
        base: line(text(pr, "baseRefName"), NAME_MAX),
        head_commit: text(pr, "headRefOid").to_string(),
        open: text(pr, "state") == "OPEN",
        draft: flag(pr, "isDraft"),
        conflicts: mergeable == "CONFLICTING" || status == "DIRTY",
        checking: mergeable == "UNKNOWN" || status == "UNKNOWN",
        review: line(text(pr, "reviewDecision"), NAME_MAX),
        required_failed,
        required_running,
        default_method: MergeMethod::parse(text(r, "viewerDefaultMergeMethod"))
            .filter(|m| methods.contains(m))
            .or(methods.first().copied()),
        methods,
        can_write: matches!(text(r, "viewerPermission"), "ADMIN" | "MAINTAIN" | "WRITE"),
        queue: flag(pr, "isMergeQueueEnabled"),
        auto: pr["autoMergeRequest"].is_object().then(|| {
            MergeMethod::parse(text(&pr["autoMergeRequest"], "mergeMethod"))
                .unwrap_or(MergeMethod::Merge)
        }),
        can_auto: flag(pr, "viewerCanEnableAutoMerge"),
        can_stop_auto: flag(pr, "viewerCanDisableAutoMerge"),
        can_ready: flag(pr, "viewerCanUpdate"),
        can_close: flag(pr, "viewerCanClose"),
        can_reopen: flag(pr, "viewerCanReopen"),
        status,
    }
}

/// `owner` and `name` of a repository on github.com, in the characters GitHub allows.
fn owner_name(repo: &str) -> Result<(&str, &str), String> {
    let ok = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    repo.split_once('/')
        .filter(|(o, n)| ok(o) && ok(n))
        .ok_or_else(|| t!("Not a GitHub repository.").into())
}

/// The review threads of pull request `number` of `repo`, and what decides its merge.
pub fn pr_work(gh: &dyn GitRunner, cwd: &Path, repo: &str, number: u64) -> Result<PrWork, String> {
    let (owner, name) = owner_name(repo)?;
    let query = format!("query={}", work_query());
    let (owner, name) = (format!("owner={owner}"), format!("name={name}"));
    let num = format!("number={number}");
    let mut after: Option<String> = None;
    let mut work: Option<PrWork> = None;
    for _ in 0..THREAD_PAGES {
        let cursor = after.as_ref().map(|c| format!("after={c}"));
        let mut args = vec![
            "api", "graphql", "-f", &query, "-f", &owner, "-f", &name, "-F", &num,
        ];
        if let Some(c) = &cursor {
            args.extend(["-f", c.as_str()]);
        }
        let out = gh.run(&args, cwd, true).map_err(|e| gh_error(&e))?;
        let v: Value =
            serde_json::from_str(&out).map_err(|_| t!("gh's answer could not be read."))?;
        let r = &v["data"]["repository"];
        if !r["pullRequest"].is_object() {
            return Err(t!("gh's answer has no pull request.").into());
        }
        let page = &r["pullRequest"]["reviewThreads"];
        let w = work.get_or_insert_with(|| PrWork {
            facts: parse_facts(repo, number, r),
            threads: vec![],
            more_threads: 0,
        });
        w.threads.extend(parse_threads(&page["nodes"]));
        w.more_threads =
            (page["totalCount"].as_u64().unwrap_or(0) as usize).saturating_sub(w.threads.len());
        after = page["pageInfo"]["endCursor"]
            .as_str()
            .filter(|_| page["pageInfo"]["hasNextPage"].as_bool() == Some(true))
            .map(String::from);
        if after.is_none() {
            w.more_threads = 0;
            break;
        }
    }
    work.ok_or_else(|| t!("gh's answer has no pull request.").into())
}

/// "a", "a and b", "a, b and 3 more".
fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => t!("{a} and {b}", a = a, b = b),
        [a, b, rest @ ..] => t!("{a}, {b} and {n} more", n = rest.len(), a = a, b = b),
    }
}

/// Why this open pull request can't be merged now, or None when it can. `unresolved`: how many
/// of its threads are.
pub fn merge_block(f: &MergeFacts, unresolved: usize) -> Option<String> {
    let base = &f.base;
    let blocked = f.status == "BLOCKED";
    // GitHub says itself that nothing required is missing.
    let clear = matches!(f.status.as_str(), "CLEAN" | "UNSTABLE" | "HAS_HOOKS");
    if !f.can_write {
        Some(t!("You can\u{2019}t merge into this repository.").into())
    } else if f.draft {
        Some(t!("It is a draft. Mark it ready for review first.").into())
    } else if f.conflicts {
        Some(t!("It has conflicts with {base}.", base = base))
    } else if f.checking {
        Some(t!("GitHub is still checking whether it can be merged.").into())
    } else if !clear && !f.required_failed.is_empty() {
        Some(t!(
            "A required check failed: {checks}.",
            checks = names(&f.required_failed)
        ))
    } else if blocked && f.review == "CHANGES_REQUESTED" {
        Some(t!("A reviewer asked for changes.").into())
    } else if blocked && f.review == "REVIEW_REQUIRED" {
        Some(t!("It needs an approving review.").into())
    } else if !clear && !f.required_running.is_empty() {
        Some(t!(
            "A required check hasn’t finished: {checks}.",
            checks = names(&f.required_running)
        ))
    } else if f.status == "BEHIND" {
        Some(t!(
            "It is behind {base}. Update the branch first.",
            base = base
        ))
    } else if blocked && unresolved > 0 {
        Some(t!(
            "The rules for {base} don’t allow it yet. They may need every thread resolved.",
            base = base
        ))
    } else if blocked {
        Some(t!("The rules for {base} don’t allow it yet.", base = base))
    } else if f.queue {
        Some(t!(
            "{base} has a merge queue. Merge it on GitHub.",
            base = base
        ))
    } else if f.methods.is_empty() {
        Some(t!("The repository allows no way to merge.").into())
    } else {
        None
    }
}

/// Merge when checks pass can be offered: the repository allows it, it is not on yet, and there
/// is something to wait for that isn't the author's to fix first.
pub fn can_merge_later(f: &MergeFacts, unresolved: usize) -> bool {
    f.can_auto
        && f.can_write
        && f.auto.is_none()
        && !f.draft
        && !f.conflicts
        && !f.checking
        && !f.queue
        && !f.methods.is_empty()
        && merge_block(f, unresolved).is_some()
}

/// One change to a pull request, made on the user's click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrStep {
    Ready,
    Close,
    Reopen,
    Merge(MergeAsk),
    /// Merge when the base branch's requirements are met.
    MergeLater(MergeAsk),
    StopMergeLater,
}

/// The merge the user was asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeAsk {
    pub method: MergeMethod,
    pub head: String,
    pub base: String,
    pub head_commit: String,
}

/// The question before a merge: it names the branches and the method.
pub fn merge_question(a: &MergeAsk, later: bool) -> String {
    let (head, base, how) = (&a.head, &a.base, a.method.words());
    if later {
        t!(
            "Merge {head} into {base} with {how} as soon as what {base} requires has passed? \
             If it has passed by now, it merges at once.",
            head = head,
            base = base,
            how = how
        )
    } else {
        t!(
            "Merge {head} into {base} with {how}?",
            head = head,
            base = base,
            how = how
        )
    }
}

/// gh's arguments for `step`.
fn step_args(repo: &str, number: u64, step: &PrStep) -> Vec<String> {
    let verb = match step {
        PrStep::Ready => "ready",
        PrStep::Close => "close",
        PrStep::Reopen => "reopen",
        PrStep::Merge(_) | PrStep::MergeLater(_) | PrStep::StopMergeLater => "merge",
    };
    let mut args = vec![
        "pr".to_string(),
        verb.into(),
        number.to_string(),
        format!("--repo={repo}"),
    ];
    match step {
        PrStep::Merge(a) | PrStep::MergeLater(a) => {
            args.push(a.method.flag().into());
            args.push(format!("--match-head-commit={}", a.head_commit));
        }
        PrStep::StopMergeLater => args.push("--disable-auto".into()),
        _ => {}
    }
    if matches!(step, PrStep::MergeLater(_)) {
        args.push("--auto".into());
    }
    args
}

/// gh's first line says what went wrong; the next ones offer flags the app doesn't use.
fn step_error(e: &GitError) -> String {
    let first = e
        .stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('!'));
    match first {
        Some(l) if !e.spawn_failed() => {
            let l = l
                .trim_start_matches("X ")
                .trim_start_matches("GraphQL: ")
                .trim_start_matches("failed to run git: ");
            l.chars().take(300).collect()
        }
        _ => gh_error(e),
    }
}

/// Makes the change. A merge first asks GitHub where the pull request goes now: the base can
/// move (its own base merged and was deleted), and the user agreed to one branch.
pub fn pr_step(
    gh: &dyn GitRunner,
    cwd: &Path,
    repo: &str,
    number: u64,
    step: &PrStep,
) -> Result<(), String> {
    owner_name(repo)?;
    if number == 0 {
        return Err(t!("Not a pull request number.").into());
    }
    if let PrStep::Merge(a) | PrStep::MergeLater(a) = step {
        let c = &a.head_commit;
        if !(c.len() == 40 || c.len() == 64) || !c.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(
                t!("The pull request\u{2019}s commit isn\u{2019}t known. Refresh first.").into(),
            );
        }
        let n = number.to_string();
        let r = format!("--repo={repo}");
        let out = gh
            .run(&["pr", "view", &n, &r, "--json=baseRefName"], cwd, true)
            .map_err(|e| step_error(&e))?;
        let v: Value =
            serde_json::from_str(&out).map_err(|_| t!("gh's answer could not be read."))?;
        let now = line(text(&v, "baseRefName"), NAME_MAX);
        if now != a.base {
            return Err(t!(
                "It now goes into {now}, not {base}. Nothing was merged.",
                now = now,
                base = a.base
            ));
        }
    }
    let args = step_args(repo, number, step);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    gh.run(&argv, cwd, true)
        .map(|_| ())
        .map_err(|e| step_error(&e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    type Out = Result<String, GitError>;

    const SHA: &str = "75cfcc8f737c2abf8af854f2fa7e33dee807cbf7";

    fn answer(threads: Value, next: Option<&str>) -> Value {
        json!({"data":{"repository":{
          "mergeCommitAllowed":true,"squashMergeAllowed":true,"rebaseMergeAllowed":false,
          "viewerDefaultMergeMethod":"SQUASH","viewerPermission":"WRITE",
          "pullRequest":{"state":"OPEN","isDraft":false,"headRefName":"feat/x","baseRefName":"main","headRefOid":SHA,
            "mergeable":"MERGEABLE","mergeStateStatus":"CLEAN","reviewDecision":null,"isMergeQueueEnabled":false,
            "autoMergeRequest":null,"viewerCanEnableAutoMerge":true,"viewerCanDisableAutoMerge":false,
            "viewerCanUpdate":true,"viewerCanClose":true,"viewerCanReopen":false,
            "commits":{"nodes":[{"commit":{"statusCheckRollup":{"contexts":{"nodes":[
              {"__typename":"CheckRun","name":"lint","status":"COMPLETED","conclusion":"FAILURE","isRequired":false},
              {"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"FAILURE","isRequired":true},
              {"__typename":"StatusContext","context":"ci/x","state":"PENDING","isRequired":true}]}}}}]},
            "reviewThreads":{"totalCount":9,"pageInfo":{"hasNextPage":next.is_some(),"endCursor":next},"nodes":threads}}}}})
    }

    #[test]
    fn a_later_run_of_the_same_job_replaces_the_earlier_one() {
        let run = |name: &str, event: &str, at: &str, conclusion: &str| {
            json!({"__typename":"CheckRun","name":name,"status":"COMPLETED","conclusion":conclusion,
                "startedAt":at,"checkSuite":{"workflowRun":{"event":event,"workflow":{"name":"ci"}}}})
        };
        let status = json!({"__typename":"StatusContext","context":"ci/x","state":"PENDING"});
        let all = json!([
            run("test", "push", "2026-01-01T00:00:02Z", "SUCCESS"),
            run("test", "push", "2026-01-01T00:00:01Z", "CANCELLED"),
            run("test", "pull_request", "2026-01-01T00:00:00Z", "FAILURE"),
            status,
            status
        ]);
        let left: Vec<&str> = newest_runs(&all)
            .iter()
            .map(|c| text(c, "conclusion"))
            .collect();
        assert_eq!(left, ["SUCCESS", "FAILURE", "", ""]);
        assert!(newest_runs(&Value::Null).is_empty());
    }

    fn facts() -> MergeFacts {
        let mut f = parse_facts(
            "acme/app",
            42,
            &answer(json!([]), None)["data"]["repository"],
        );
        f.required_failed.clear();
        f.required_running.clear();
        f
    }

    #[test]
    fn reads_the_facts_and_every_page_of_threads() {
        let seen = RefCell::new(Vec::<Vec<String>>::new());
        let gh = |args: &[&str], _: &Path, _: bool| -> Out {
            seen.borrow_mut()
                .push(args.iter().map(|a| a.to_string()).collect());
            let first = seen.borrow().len() == 1;
            Ok(answer(crate::threads::tests::nodes(), first.then_some("CUR==")).to_string())
        };
        let w = pr_work(&gh, Path::new("/r"), "acme/app", 42).unwrap();
        assert_eq!(w.threads.len(), 8);
        assert_eq!(w.more_threads, 0, "the last page was read");
        let f = &w.facts;
        assert_eq!((f.head.as_str(), f.base.as_str()), ("feat/x", "main"));
        assert_eq!(f.head_commit, SHA);
        assert_eq!(f.methods, [MergeMethod::Merge, MergeMethod::Squash]);
        assert_eq!(f.default_method, Some(MergeMethod::Squash));
        assert_eq!(f.required_failed, ["test"]);
        assert_eq!(f.required_running, ["ci/x"]);
        assert!(f.open && f.can_write && f.can_auto && f.auto.is_none());
        let seen = seen.borrow();
        assert_eq!(
            seen[0][4..],
            ["-f", "owner=acme", "-f", "name=app", "-F", "number=42"]
        );
        assert_eq!(seen[1][10..], ["-f", "after=CUR=="]);
        assert!(!seen[0][3].contains("acme"), "values are variables");
        assert_eq!(
            work_query().matches('{').count(),
            work_query().matches('}').count()
        );
    }

    #[test]
    fn stops_after_some_pages_and_says_how_many_are_left() {
        let gh = |_: &[&str], _: &Path, _: bool| -> Out {
            let one = json!([{"id":"PRRT_1","path":"a"}]);
            Ok(answer(one, Some("more")).to_string())
        };
        let w = pr_work(&gh, Path::new("/r"), "acme/app", 42).unwrap();
        assert_eq!((w.threads.len(), w.more_threads), (THREAD_PAGES, 4));
        let gh = |_: &[&str], _: &Path, _: bool| -> Out {
            Ok(r#"{"data":{"repository":{"pullRequest":null}}}"#.into())
        };
        assert!(pr_work(&gh, Path::new("/r"), "acme/app", 42).is_err());
        assert!(pr_work(&gh, Path::new("/r"), "a/b/c", 42).is_err());
    }

    #[test]
    fn the_repository_is_the_one_on_the_pull_requests_page() {
        let repo = |url: &str| {
            let j = json!({"number":1,"url":url}).to_string();
            let pr = crate::review::parse_pr_view(&j).unwrap();
            pr.repo().map(String::from)
        };
        assert_eq!(
            repo("https://github.com/acme/app/pull/1").as_deref(),
            Some("acme/app")
        );
        assert_eq!(repo("https://github.com/acme/app/x/pull/1"), None);
        assert_eq!(repo(""), None);
    }

    #[test]
    fn says_why_merge_is_off() {
        let with = |f: &dyn Fn(&mut MergeFacts)| {
            let mut x = facts();
            f(&mut x);
            merge_block(&x, 0).unwrap_or_default()
        };
        assert_eq!(merge_block(&facts(), 3), None);
        // A failing check that isn't required doesn't stop it.
        assert_eq!(with(&|f| f.status = "UNSTABLE".into()), "");
        assert_eq!(with(&|f| f.required_failed = vec!["old".into()]), "");
        let blocked = |f: &mut MergeFacts| f.status = "BLOCKED".into();
        for (why, got) in [
            ("a draft", with(&|f| f.draft = true)),
            ("conflicts with main", with(&|f| f.conflicts = true)),
            ("still checking", with(&|f| f.checking = true)),
            (
                "required check failed: a, b and 2 more.",
                with(&|f| {
                    blocked(f);
                    f.required_failed = ["a", "b", "c", "d"].map(String::from).into();
                }),
            ),
            (
                "hasn\u{2019}t finished: ci/x.",
                with(&|f| {
                    blocked(f);
                    f.required_running = vec!["ci/x".into()];
                }),
            ),
            (
                "needs an approving review",
                with(&|f| {
                    blocked(f);
                    f.review = "REVIEW_REQUIRED".into();
                }),
            ),
            (
                "asked for changes",
                with(&|f| {
                    blocked(f);
                    f.review = "CHANGES_REQUESTED".into();
                }),
            ),
            ("rules for main", with(&blocked)),
            ("behind main", with(&|f| f.status = "BEHIND".into())),
            ("merge queue", with(&|f| f.queue = true)),
            ("can\u{2019}t merge", with(&|f| f.can_write = false)),
            ("no way to merge", with(&|f| f.methods.clear())),
        ] {
            assert!(got.contains(why), "{why}: {got}");
        }
        let mut f = facts();
        blocked(&mut f);
        assert!(merge_block(&f, 1)
            .unwrap()
            .contains("every thread resolved"));
    }

    #[test]
    fn merging_later_is_offered_only_when_there_is_something_to_wait_for() {
        assert!(!can_merge_later(&facts(), 0), "it can be merged now");
        let mut f = facts();
        f.status = "BLOCKED".into();
        f.required_running = vec!["ci/x".into()];
        assert!(can_merge_later(&f, 0));
        for not in [
            MergeFacts {
                can_auto: false,
                ..f.clone()
            },
            MergeFacts {
                auto: Some(MergeMethod::Squash),
                ..f.clone()
            },
            MergeFacts {
                conflicts: true,
                ..f.clone()
            },
            MergeFacts {
                draft: true,
                ..f.clone()
            },
        ] {
            assert!(!can_merge_later(&not, 0));
        }
    }

    fn ask(method: MergeMethod) -> MergeAsk {
        MergeAsk {
            method,
            head: "feat/x".into(),
            base: "main".into(),
            head_commit: SHA.into(),
        }
    }

    #[test]
    fn the_question_names_the_branches_and_the_method() {
        assert_eq!(
            merge_question(&ask(MergeMethod::Squash), false),
            "Merge feat/x into main with a squash (one commit)?"
        );
        assert!(merge_question(&ask(MergeMethod::Rebase), true)
            .starts_with("Merge feat/x into main with a rebase as soon as"));
    }

    #[test]
    fn every_step_is_one_gh_command_on_our_repo() {
        let seen = RefCell::new(Vec::<String>::new());
        let gh = |args: &[&str], _: &Path, _: bool| -> Out {
            seen.borrow_mut().push(args.join(" "));
            Ok(r#"{"baseRefName":"main"}"#.into())
        };
        let head = format!("--match-head-commit={SHA}");
        for (step, want) in [
            (PrStep::Ready, "ready 42 --repo=acme/app".to_string()),
            (PrStep::Close, "close 42 --repo=acme/app".into()),
            (PrStep::Reopen, "reopen 42 --repo=acme/app".into()),
            (
                PrStep::StopMergeLater,
                "merge 42 --repo=acme/app --disable-auto".into(),
            ),
            (
                PrStep::Merge(ask(MergeMethod::Merge)),
                format!("merge 42 --repo=acme/app --merge {head}"),
            ),
            (
                PrStep::Merge(ask(MergeMethod::Squash)),
                format!("merge 42 --repo=acme/app --squash {head}"),
            ),
            (
                PrStep::Merge(ask(MergeMethod::Rebase)),
                format!("merge 42 --repo=acme/app --rebase {head}"),
            ),
            (
                PrStep::MergeLater(ask(MergeMethod::Squash)),
                format!("merge 42 --repo=acme/app --squash {head} --auto"),
            ),
        ] {
            seen.borrow_mut().clear();
            pr_step(&gh, Path::new("/r"), "acme/app", 42, &step).unwrap();
            let seen = seen.borrow();
            assert_eq!(seen.last().unwrap(), &format!("pr {want}"));
            let merges = matches!(step, PrStep::Merge(_) | PrStep::MergeLater(_));
            assert_eq!(seen.len(), if merges { 2 } else { 1 });
        }
    }

    #[test]
    fn a_merge_the_user_did_not_agree_to_is_not_made() {
        let gh = |args: &[&str], _: &Path, _: bool| -> Out {
            assert_ne!(args[1], "merge");
            Ok(r#"{"baseRefName":"release"}"#.into())
        };
        let cwd = Path::new("/r");
        let step = PrStep::Merge(ask(MergeMethod::Merge));
        let e = pr_step(&gh, cwd, "acme/app", 42, &step).unwrap_err();
        assert!(e.contains("now goes into release, not main"), "{e}");
        let step = PrStep::Merge(MergeAsk {
            head_commit: String::new(),
            ..ask(MergeMethod::Merge)
        });
        assert!(pr_step(&gh, cwd, "acme/app", 42, &step).is_err());
        assert!(pr_step(&gh, cwd, "acme/app", 0, &PrStep::Close).is_err());
        assert!(pr_step(&gh, cwd, "--repo=x/y", 1, &PrStep::Close).is_err());
    }

    #[test]
    fn a_refusal_is_ghs_first_line() {
        let gh = |args: &[&str], _: &Path, _: bool| -> Out {
            if args[1] == "view" {
                return Ok(r#"{"baseRefName":"main"}"#.into());
            }
            Err(GitError {
                message: "Command failed".into(),
                stderr: "X Pull request acme/app#42 is not mergeable: the base branch policy prohibits the merge.\n\
                         To have the pull request merged after all the requirements have been met, add the `--auto` flag.\n\
                         To use administrator privileges to immediately merge the pull request, add the `--admin` flag.\n"
                    .into(),
                ..GitError::default()
            })
        };
        let step = PrStep::Merge(ask(MergeMethod::Merge));
        assert_eq!(
            pr_step(&gh, Path::new("/r"), "acme/app", 42, &step).unwrap_err(),
            "Pull request acme/app#42 is not mergeable: the base branch policy prohibits the merge."
        );
        let gone = |_: &[&str], _: &Path, _: bool| -> Out {
            Err(GitError::new("spawn gh: No such file or directory"))
        };
        assert_eq!(
            pr_step(&gone, Path::new("/r"), "acme/app", 42, &PrStep::Ready).unwrap_err(),
            "gh is not installed."
        );
    }
}

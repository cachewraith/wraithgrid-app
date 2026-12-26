//! What the Changes panel reviews besides the uncommitted diff (port twin:
//! `src/main/git-review.ts`): the whole branch against where it left the remote's default
//! branch, and, through GitHub's own `gh`, the branch's pull request and the repository's
//! issues. (A turn's diff is checkpoint.rs's `turn_diff`.) gh runs as an argv array through the
//! same runner as git, never a shell, always with `--repo` from our own remote's URL, and only
//! for github.com remotes, like pr.rs. Its JSON is parsed here by pure functions; text is capped,
//! links are kept only when they are https (pull request and issue pages: github.com only).

use std::path::Path;
use wraithgrid_i18n::{t, tr};

use serde::Serialize;
use serde_json::Value;

use crate::git::{current_branch, diff_args, pick_remote, read_patch, DETACHED, REMOTE_URL};
use crate::pr::{default_base, parse_remote_branches, GhState};
use crate::runner::{GitError, GitRunner};

/// A read-only patch for one of the panel's sources (Last turn, Branch).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDiff {
    pub patch: String,
    pub truncated: bool,
    /// What it is compared with: the turn's id, or `origin/main`.
    pub base: String,
    /// The new side is the work tree as it is now (a running turn, the branch's own edits).
    pub live: bool,
    /// When the turn's checkpoint was made (Unix seconds); None for a branch.
    pub at: Option<i64>,
}

/// Everything this branch changes: the work tree (committed and uncommitted, tracked files)
/// against its merge-base with the remote's default branch.
pub fn branch_diff(
    run: &dyn GitRunner,
    cwd: &Path,
    ignore_whitespace: bool,
) -> Result<SourceDiff, String> {
    let diff = || -> Result<Result<SourceDiff, String>, GitError> {
        let Some(remote) = pick_remote(run, cwd)? else {
            return Ok(Err(
                t!("This repository has no remote to compare with.").into()
            ));
        };
        let refs = format!("refs/remotes/{remote}");
        let listed = run.run(&["for-each-ref", "--format=%(refname)", &refs], cwd, false)?;
        let branches = parse_remote_branches(&listed, &remote, "");
        let head = format!("refs/remotes/{remote}/HEAD");
        let symbolic = run
            .run(&["symbolic-ref", "--quiet", &head], cwd, false)
            .unwrap_or_default();
        let base = default_base(&symbolic, &remote, &branches);
        if !branches.contains(&base) {
            return Ok(Err(t!(
                "{remote} has no default branch to compare with yet. Fetch it first.",
                remote = remote
            )));
        }
        let target = format!("refs/remotes/{remote}/{base}");
        let fork = match run.run(&["merge-base", "HEAD", &target], cwd, false) {
            Ok(sha) => sha.trim().to_string(),
            Err(_) => {
                return Ok(Err(t!(
                    "This branch has no commit in common with {remote}/{base}.",
                    remote = remote,
                    base = base
                )))
            }
        };
        let mut args = vec!["diff"];
        args.extend(diff_args(ignore_whitespace));
        args.extend([fork.as_str(), "--"]);
        let (patch, truncated) = read_patch(run, &args, cwd)?;
        Ok(Ok(SourceDiff {
            patch,
            truncated,
            base: format!("{remote}/{base}"),
            live: true,
            at: None,
        }))
    };
    diff().unwrap_or_else(|e| Err(e.first_line()))
}

// ---- gh: pull request and issues ---------------------------------------------------------

/// Text from GitHub, at most: a title, a description or comment, a name.
pub const GH_TITLE_MAX: usize = 300;
pub const GH_BODY_MAX: usize = 65_536;
pub const GH_COMMENT_MAX: usize = 20_000;
pub(crate) const GH_NAME_MAX: usize = 200;
/// Rows kept of each list (the newest when there are more).
pub const GH_ROWS_MAX: usize = 100;
/// Issues listed at once (`gh issue list --limit`).
pub const ISSUES_LIMIT: usize = 50;
const URL_MAX: usize = 2000;

const PR_FIELDS: &str = "--json=number,title,body,state,isDraft,url,headRefName,baseRefName,reviewDecision,statusCheckRollup,reviews,comments,mergeable";
const ISSUE_LIST_FIELDS: &str = "--json=number,title,labels,author,updatedAt,url";
const ISSUE_FIELDS: &str = "--json=number,title,body,author,labels,comments,url,state";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
}

/// A check's outcome, the only thing its colour says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckState {
    Pass,
    Fail,
    Pending,
    Skipped,
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrCheck {
    pub name: String,
    pub state: CheckState,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrReview {
    pub author: String,
    /// `approved`, `changes-requested`, `commented`, `dismissed`, `pending`.
    pub state: String,
    pub body: String,
    /// ISO time, or empty.
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GhComment {
    pub author: String,
    pub body: String,
    /// ISO time, or empty.
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrView {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub state: PrState,
    pub url: String,
    pub head: String,
    pub base: String,
    /// `approved`, `changes-requested`, `review-required`, or None.
    pub review_decision: Option<String>,
    /// `mergeable`, `conflicting`, or None (unknown).
    pub mergeable: Option<String>,
    pub checks: Vec<PrCheck>,
    pub reviews: Vec<PrReview>,
    pub comments: Vec<GhComment>,
}

/// The branch's pull request when gh can say; `pr` None: gh found none (or can't be used).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrLookup {
    pub gh: GhState,
    pub pr: Option<PrView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueRow {
    pub number: u64,
    pub title: String,
    pub labels: Vec<String>,
    pub author: String,
    /// ISO time, or empty.
    pub updated_at: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueList {
    pub gh: GhState,
    pub issues: Vec<IssueRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueView {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub author: String,
    pub labels: Vec<String>,
    pub comments: Vec<GhComment>,
    pub url: String,
    pub closed: bool,
}

/// At most `max` characters of `s`, control characters other than newlines and tabs dropped.
pub(crate) fn clean(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .take(max)
        .collect()
}

/// One line: newlines and tabs become spaces too.
pub(crate) fn line(s: &str, max: usize) -> String {
    clean(s, max)
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_string()
}

pub(crate) fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// A link to open in the browser: https only, no spaces or control characters; `github`:
/// on github.com (a pull request or issue page).
pub fn safe_url(s: &str, github: bool) -> Option<String> {
    let ok = s.len() <= URL_MAX
        && if github {
            s.starts_with("https://github.com/")
        } else {
            s.starts_with("https://") && s.len() > "https://".len()
        }
        && !s.chars().any(|c| c.is_whitespace() || c.is_control());
    ok.then(|| s.to_string())
}

pub(crate) fn login(v: &Value) -> String {
    line(text(&v["author"], "login"), GH_NAME_MAX)
}

/// An ISO time as gh prints it (`2026-12-01T10:00:00Z`), or empty for anything else.
pub(crate) fn time(v: &Value, key: &str) -> String {
    let t = text(v, key);
    let ok = t.len() <= 40
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b':' | b'.' | b'+'));
    if ok {
        t.to_string()
    } else {
        String::new()
    }
}

/// `CHANGES_REQUESTED` → `changes-requested`; None for an empty or odd value.
fn kebab(s: &str) -> Option<String> {
    let ok =
        !s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_');
    ok.then(|| s.to_ascii_lowercase().replace('_', "-"))
}

/// The last `max` rows of a list: the newest, as gh lists oldest first.
fn last_rows(v: &Value, max: usize) -> &[Value] {
    let all = v.as_array().map(Vec::as_slice).unwrap_or(&[]);
    &all[all.len().saturating_sub(max)..]
}

fn labels(v: &Value) -> Vec<String> {
    last_rows(&v["labels"], GH_ROWS_MAX)
        .iter()
        .map(|l| line(text(l, "name"), GH_NAME_MAX))
        .filter(|l| !l.is_empty())
        .collect()
}

fn comments(v: &Value) -> Vec<GhComment> {
    last_rows(&v["comments"], GH_ROWS_MAX)
        .iter()
        .map(|c| GhComment {
            author: login(c),
            body: clean(text(c, "body"), GH_COMMENT_MAX),
            at: time(c, "createdAt"),
        })
        .collect()
}

/// One entry of `statusCheckRollup`: a check run (Actions) or a commit status (other CI).
pub fn parse_check(v: &Value) -> PrCheck {
    let (name, state, url) = if text(v, "__typename") == "StatusContext" {
        let state = match text(v, "state") {
            "SUCCESS" => CheckState::Pass,
            "FAILURE" | "ERROR" => CheckState::Fail,
            _ => CheckState::Pending,
        };
        (text(v, "context"), state, text(v, "targetUrl"))
    } else {
        let state = if text(v, "status") != "COMPLETED" {
            CheckState::Pending
        } else {
            match text(v, "conclusion") {
                "SUCCESS" => CheckState::Pass,
                "SKIPPED" => CheckState::Skipped,
                "NEUTRAL" | "STALE" => CheckState::Neutral,
                _ => CheckState::Fail,
            }
        };
        (text(v, "name"), state, text(v, "detailsUrl"))
    };
    PrCheck {
        name: line(name, GH_NAME_MAX),
        state,
        url: safe_url(url, false),
    }
}

/// A run GitHub cancelled because a later one of the same workflow took over: not a failure.
fn was_replaced(c: &Value, all: &Value) -> bool {
    text(c, "conclusion") == "CANCELLED"
        && all.as_array().is_some_and(|all| {
            all.iter().any(|d| {
                text(d, "name") == text(c, "name")
                    && text(d, "workflowName") == text(c, "workflowName")
                    && text(d, "startedAt") > text(c, "startedAt")
            })
        })
}

/// `gh pr view --json …` output.
pub fn parse_pr_view(json: &str) -> Result<PrView, String> {
    let v: Value = serde_json::from_str(json).map_err(|_| t!("gh's answer could not be read."))?;
    let number = v["number"]
        .as_u64()
        .ok_or(t!("gh's answer has no number."))?;
    let state = match text(&v, "state") {
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        _ if v["isDraft"].as_bool() == Some(true) => PrState::Draft,
        _ => PrState::Open,
    };
    let mergeable = match text(&v, "mergeable") {
        "MERGEABLE" => Some("mergeable".into()),
        "CONFLICTING" => Some("conflicting".into()),
        _ => None,
    };
    Ok(PrView {
        number,
        title: line(text(&v, "title"), GH_TITLE_MAX),
        body: clean(text(&v, "body"), GH_BODY_MAX),
        state,
        url: safe_url(text(&v, "url"), true).unwrap_or_default(),
        head: line(text(&v, "headRefName"), GH_NAME_MAX),
        base: line(text(&v, "baseRefName"), GH_NAME_MAX),
        review_decision: kebab(text(&v, "reviewDecision")),
        mergeable,
        checks: last_rows(&v["statusCheckRollup"], GH_ROWS_MAX)
            .iter()
            .filter(|c| !was_replaced(c, &v["statusCheckRollup"]))
            .map(parse_check)
            .collect(),
        reviews: last_rows(&v["reviews"], GH_ROWS_MAX)
            .iter()
            .map(|r| PrReview {
                author: login(r),
                state: kebab(text(r, "state")).unwrap_or_else(|| "commented".into()),
                body: clean(text(r, "body"), GH_COMMENT_MAX),
                at: time(r, "submittedAt"),
            })
            .collect(),
        comments: comments(&v),
    })
}

/// `gh issue list --json …` output; rows without a number are dropped.
pub fn parse_issue_list(json: &str) -> Result<Vec<IssueRow>, String> {
    let v: Value = serde_json::from_str(json).map_err(|_| t!("gh's answer could not be read."))?;
    let rows = v.as_array().ok_or(t!("gh's answer is not a list."))?;
    Ok(rows
        .iter()
        .take(ISSUES_LIMIT)
        .filter_map(|r| {
            Some(IssueRow {
                number: r["number"].as_u64()?,
                title: line(text(r, "title"), GH_TITLE_MAX),
                labels: labels(r),
                author: login(r),
                updated_at: time(r, "updatedAt"),
                url: safe_url(text(r, "url"), true).unwrap_or_default(),
            })
        })
        .collect())
}

/// `gh issue view N --json …` output.
pub fn parse_issue_view(json: &str) -> Result<IssueView, String> {
    let v: Value = serde_json::from_str(json).map_err(|_| t!("gh's answer could not be read."))?;
    Ok(IssueView {
        number: v["number"]
            .as_u64()
            .ok_or(t!("gh's answer has no number."))?,
        title: line(text(&v, "title"), GH_TITLE_MAX),
        body: clean(text(&v, "body"), GH_BODY_MAX),
        author: login(&v),
        labels: labels(&v),
        comments: comments(&v),
        url: safe_url(text(&v, "url"), true).unwrap_or_default(),
        closed: text(&v, "state") == "CLOSED",
    })
}

/// `owner/repo` of a github.com remote URL, or None for any other host.
pub fn github_repo(remote_url: &str) -> Option<String> {
    let m = REMOTE_URL.captures(remote_url.trim())?;
    if &m[1] != "github.com" {
        return None;
    }
    let repo = &m[2];
    Some(repo.strip_suffix(".git").unwrap_or(repo).to_string())
}

/// gh's error as one line: its last line says what failed (earlier ones are warnings).
pub(crate) fn gh_error(e: &GitError) -> String {
    if e.spawn_failed() {
        return t!("gh is not installed.").into();
    }
    let text = if e.stderr.trim().is_empty() {
        &e.message
    } else {
        &e.stderr
    };
    let line = text
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or(t!("gh failed"));
    line.chars().take(300).collect()
}

/// The `--repo` gh is pointed at (our remote's, on github.com), or why gh can't be asked.
pub(crate) fn gh_repo(
    run: &dyn GitRunner,
    gh: &dyn GitRunner,
    cwd: &Path,
) -> Result<Result<String, GhState>, String> {
    let Some(remote) = pick_remote(run, cwd).map_err(|e| e.first_line())? else {
        return Err(t!("This repository has no remote.").into());
    };
    let url = run
        .run(&["remote", "get-url", &remote], cwd, false)
        .map_err(|e| e.first_line())?;
    let Some(repo) = github_repo(&url) else {
        return Ok(Err(GhState::NotGithub));
    };
    Ok(
        match gh.run(&["auth", "status", "--hostname", "github.com"], cwd, false) {
            Ok(_) => Ok(repo),
            Err(e) if e.spawn_failed() => Err(GhState::Missing),
            Err(_) => Err(GhState::SignedOut),
        },
    )
}

/// The current branch's pull request through gh (`pr` None when it has none).
pub fn pr_view(run: &dyn GitRunner, gh: &dyn GitRunner, cwd: &Path) -> Result<PrLookup, String> {
    let branch = current_branch(run, cwd)
        .map_err(|e| e.first_line())?
        .ok_or(tr(DETACHED))?;
    let repo = match gh_repo(run, gh, cwd)? {
        Ok(repo) => repo,
        Err(state) => {
            return Ok(PrLookup {
                gh: state,
                pr: None,
            })
        }
    };
    let repo = format!("--repo={repo}");
    match gh.run(&["pr", "view", &repo, PR_FIELDS, "--", &branch], cwd, true) {
        Ok(out) => Ok(PrLookup {
            gh: GhState::Ready,
            pr: Some(parse_pr_view(&out)?),
        }),
        Err(e) if e.stderr.contains("no pull requests found") => Ok(PrLookup {
            gh: GhState::Ready,
            pr: None,
        }),
        Err(e) => Err(gh_error(&e)),
    }
}

/// The repository's open (or closed) issues, newest activity first, at most [`ISSUES_LIMIT`];
/// `mine`: only those assigned to the signed-in user.
pub fn issue_list(
    run: &dyn GitRunner,
    gh: &dyn GitRunner,
    cwd: &Path,
    closed: bool,
    mine: bool,
) -> Result<IssueList, String> {
    let repo = match gh_repo(run, gh, cwd)? {
        Ok(repo) => repo,
        Err(state) => {
            return Ok(IssueList {
                gh: state,
                issues: vec![],
            })
        }
    };
    let repo = format!("--repo={repo}");
    let state = if closed {
        "--state=closed"
    } else {
        "--state=open"
    };
    let limit = format!("--limit={ISSUES_LIMIT}");
    let mut args = vec!["issue", "list", &repo, state, &limit, ISSUE_LIST_FIELDS];
    if mine {
        args.push("--assignee=@me");
    }
    match gh.run(&args, cwd, true) {
        Ok(out) => Ok(IssueList {
            gh: GhState::Ready,
            issues: parse_issue_list(&out)?,
        }),
        Err(e) => Err(gh_error(&e)),
    }
}

/// One issue with its comments.
pub fn issue_view(
    run: &dyn GitRunner,
    gh: &dyn GitRunner,
    cwd: &Path,
    number: u64,
) -> Result<IssueView, String> {
    if number == 0 {
        return Err(t!("Not an issue number.").into());
    }
    let repo = match gh_repo(run, gh, cwd)? {
        Ok(repo) => repo,
        Err(GhState::Missing) => return Err(t!("gh is not installed.").into()),
        Err(GhState::SignedOut) => return Err(t!("gh is not signed in.").into()),
        Err(_) => return Err(t!("Issues are read from GitHub remotes only.").into()),
    };
    issue_view_in(gh, cwd, &repo, number)
}

/// Issue `number` of `repo` (`owner/repo`), as a chat's linked issue names it (#276).
pub fn issue_view_in(
    gh: &dyn GitRunner,
    cwd: &Path,
    repo: &str,
    number: u64,
) -> Result<IssueView, String> {
    let repo = format!("--repo={repo}");
    let n = number.to_string();
    match gh.run(&["issue", "view", &n, &repo, ISSUE_FIELDS], cwd, true) {
        Ok(out) => parse_issue_view(&out),
        Err(e) => Err(gh_error(&e)),
    }
}

/// Closes or reopens issue `number` of `repo`: only ever after a click.
pub fn issue_set_closed(
    gh: &dyn GitRunner,
    cwd: &Path,
    repo: &str,
    number: u64,
    closed: bool,
) -> Result<(), String> {
    let repo = format!("--repo={repo}");
    let n = number.to_string();
    let verb = if closed { "close" } else { "reopen" };
    gh.run(&["issue", verb, &n, &repo], cwd, true)
        .map(|_| ())
        .map_err(|e| gh_error(&e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    type Out = Result<String, GitError>;

    const PR_JSON: &str = r###"{
      "number": 42,
      "title": "Add the\tthing\n",
      "body": "## Why\n\nBecause.\u0007",
      "state": "OPEN",
      "isDraft": true,
      "url": "https://github.com/acme/app/pull/42",
      "headRefName": "feat/x",
      "baseRefName": "main",
      "reviewDecision": "CHANGES_REQUESTED",
      "mergeable": "CONFLICTING",
      "statusCheckRollup": [
        {"__typename": "CheckRun", "name": "test", "status": "COMPLETED", "conclusion": "SUCCESS", "detailsUrl": "https://github.com/acme/app/actions/runs/1"},
        {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": "javascript:alert(1)"},
        {"__typename": "CheckRun", "name": "e2e", "status": "IN_PROGRESS", "conclusion": "", "detailsUrl": ""},
        {"__typename": "CheckRun", "name": "docs", "status": "COMPLETED", "conclusion": "SKIPPED"},
        {"__typename": "StatusContext", "context": "ci/circle", "state": "ERROR", "targetUrl": "https://circleci.com/x"},
        {"__typename": "StatusContext", "context": "deploy", "state": "PENDING", "targetUrl": "http://insecure"}
      ],
      "reviews": [
        {"author": {"login": "ann"}, "state": "APPROVED", "body": "", "submittedAt": "2026-12-01T10:00:00Z"},
        {"author": {"login": "bob"}, "state": "CHANGES_REQUESTED", "body": "Fix it", "submittedAt": "bad time; rm -rf"}
      ],
      "comments": [
        {"author": {"login": "cy"}, "body": "Looks good", "createdAt": "2026-12-02T08:30:00Z"}
      ]
    }"###;

    #[test]
    fn parses_a_pull_request() {
        let pr = parse_pr_view(PR_JSON).unwrap();
        assert_eq!(pr.number, 42);
        assert_eq!(pr.title, "Add the thing");
        assert_eq!(pr.body, "## Why\n\nBecause.");
        assert_eq!(pr.state, PrState::Draft);
        assert_eq!(pr.url, "https://github.com/acme/app/pull/42");
        assert_eq!((pr.head.as_str(), pr.base.as_str()), ("feat/x", "main"));
        assert_eq!(pr.review_decision.as_deref(), Some("changes-requested"));
        assert_eq!(pr.mergeable.as_deref(), Some("conflicting"));
        let states: Vec<_> = pr
            .checks
            .iter()
            .map(|c| (c.name.as_str(), c.state))
            .collect();
        assert_eq!(
            states,
            [
                ("test", CheckState::Pass),
                ("lint", CheckState::Fail),
                ("e2e", CheckState::Pending),
                ("docs", CheckState::Skipped),
                ("ci/circle", CheckState::Fail),
                ("deploy", CheckState::Pending)
            ]
        );
        let urls: Vec<_> = pr.checks.iter().map(|c| c.url.as_deref()).collect();
        assert_eq!(
            urls,
            [
                Some("https://github.com/acme/app/actions/runs/1"),
                None,
                None,
                None,
                Some("https://circleci.com/x"),
                None
            ]
        );
        assert_eq!(pr.reviews[0].state, "approved");
        assert_eq!(pr.reviews[0].at, "2026-12-01T10:00:00Z");
        assert_eq!(pr.reviews[1].author, "bob");
        assert_eq!(pr.reviews[1].at, "", "an odd time is dropped");
        assert_eq!(pr.comments[0].body, "Looks good");
    }

    #[test]
    fn a_cancelled_run_with_a_later_one_is_left_out() {
        let j = |later: &str| {
            format!(
                r#"{{"number":1,"statusCheckRollup":[
                {{"name":"test","workflowName":"ci","status":"COMPLETED","conclusion":"CANCELLED","startedAt":"2026-01-01T00:00:01Z"}},
                {{"name":"test","workflowName":"{later}","status":"IN_PROGRESS","conclusion":"","startedAt":"2026-01-01T00:00:02Z"}}]}}"#
            )
        };
        let states = |j: &str| -> Vec<CheckState> {
            let pr = parse_pr_view(j).unwrap();
            pr.checks.iter().map(|c| c.state).collect()
        };
        assert_eq!(states(&j("ci")), [CheckState::Pending]);
        assert_eq!(states(&j("x")), [CheckState::Fail, CheckState::Pending]);
    }

    #[test]
    fn pull_request_states_and_odd_answers() {
        let with = |state: &str, draft: bool| {
            let j = format!(r#"{{"number":1,"state":"{state}","isDraft":{draft}}}"#);
            parse_pr_view(&j).unwrap().state
        };
        assert_eq!(with("OPEN", false), PrState::Open);
        assert_eq!(with("MERGED", true), PrState::Merged);
        assert_eq!(with("CLOSED", false), PrState::Closed);
        let bare = parse_pr_view(r#"{"number":3,"url":"https://evil.example/pull/3"}"#).unwrap();
        assert_eq!(bare.url, "", "a pull request page is on github.com only");
        assert_eq!(bare.review_decision, None);
        assert!(bare.checks.is_empty() && bare.reviews.is_empty());
        assert!(parse_pr_view("not json").is_err());
        assert!(parse_pr_view(r#"{"title":"x"}"#).is_err());
    }

    #[test]
    fn keeps_the_newest_rows_and_caps_text() {
        let many: Vec<String> = (0..150)
            .map(|i| {
                format!(
                    r#"{{"author":{{"login":"u{i}"}},"body":"{}"}}"#,
                    "x".repeat(30_000)
                )
            })
            .collect();
        let j = format!(r#"{{"number":1,"comments":[{}]}}"#, many.join(","));
        let pr = parse_pr_view(&j).unwrap();
        assert_eq!(pr.comments.len(), GH_ROWS_MAX);
        assert_eq!(pr.comments[0].author, "u50");
        assert_eq!(pr.comments[0].body.chars().count(), GH_COMMENT_MAX);
    }

    #[test]
    fn parses_issues() {
        let list = parse_issue_list(
            r#"[
              {"number": 7, "title": "Crash on start", "labels": [{"name": "bug", "color": "d73a4a"}], "author": {"login": "dee"}, "updatedAt": "2026-12-03T09:00:00Z", "url": "https://github.com/acme/app/issues/7"},
              {"title": "no number"},
              {"number": 8, "title": "Docs", "labels": [], "author": {"login": "app/bot"}, "updatedAt": "", "url": "file:///etc/passwd"}
            ]"#,
        )
        .unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].labels, ["bug"]);
        assert_eq!(list[0].author, "dee");
        assert_eq!(list[1].url, "");
        assert!(parse_issue_list(r#"{"number":1}"#).is_err());

        let one = parse_issue_view(
            r#"{"number": 7, "title": "Crash", "body": "Steps:\n1. open", "author": {"login": "dee"},
                "labels": [{"name": "bug"}], "url": "https://github.com/acme/app/issues/7", "state": "CLOSED",
                "comments": [{"author": {"login": "eve"}, "body": "Same here", "createdAt": "2026-12-04T00:00:00Z"}]}"#,
        )
        .unwrap();
        assert_eq!(one.body, "Steps:\n1. open");
        assert_eq!(one.comments[0].author, "eve");
        assert!(one.closed);
        assert_eq!(one.url, "https://github.com/acme/app/issues/7");
    }

    #[test]
    fn github_repo_only_from_github_remotes() {
        assert_eq!(
            github_repo("git@github.com:acme/app.git").as_deref(),
            Some("acme/app")
        );
        assert_eq!(
            github_repo("https://github.com/acme/app\n").as_deref(),
            Some("acme/app")
        );
        assert_eq!(github_repo("https://gitlab.com/acme/app.git"), None);
        assert_eq!(github_repo("https://github.com.evil/acme/app"), None);
    }

    fn git(url: &'static str) -> impl Fn(&[&str], &Path, bool) -> Out {
        move |args: &[&str], _: &Path, _: bool| -> Out {
            Ok(match args[0] {
                "rev-parse" => "feat/x\n".into(),
                "remote" if args.len() == 1 => "origin\n".into(),
                "remote" => format!("{url}\n"),
                _ => String::new(),
            })
        }
    }

    #[test]
    fn asks_gh_with_our_repo_and_branch_as_argv() {
        let seen = RefCell::new(Vec::<Vec<String>>::new());
        let gh = |args: &[&str], _: &Path, _: bool| -> Out {
            seen.borrow_mut()
                .push(args.iter().map(|a| a.to_string()).collect());
            match args[0] {
                "auth" => Ok(String::new()),
                "pr" => Ok(PR_JSON.into()),
                "issue" if args[1] == "list" => Ok("[]".into()),
                _ => Ok(r#"{"number":5}"#.into()),
            }
        };
        let g = git("git@github.com:acme/app.git");
        let r = pr_view(&g, &gh, Path::new("/r")).unwrap();
        assert_eq!(r.pr.unwrap().number, 42);
        let pr_args = seen.borrow().last().unwrap().clone();
        assert_eq!(
            pr_args,
            ["pr", "view", "--repo=acme/app", PR_FIELDS, "--", "feat/x"]
        );
        issue_list(&g, &gh, Path::new("/r"), true, false).unwrap();
        assert_eq!(
            seen.borrow().last().unwrap(),
            &[
                "issue",
                "list",
                "--repo=acme/app",
                "--state=closed",
                "--limit=50",
                ISSUE_LIST_FIELDS
            ]
        );
        assert_eq!(issue_view(&g, &gh, Path::new("/r"), 5).unwrap().number, 5);
        assert_eq!(
            seen.borrow().last().unwrap(),
            &["issue", "view", "5", "--repo=acme/app", ISSUE_FIELDS]
        );
        assert!(issue_view(&g, &gh, Path::new("/r"), 0).is_err());
        issue_list(&g, &gh, Path::new("/r"), false, true).unwrap();
        assert_eq!(
            seen.borrow().last().unwrap().last().unwrap(),
            "--assignee=@me"
        );
        issue_set_closed(&gh, Path::new("/r"), "acme/app", 5, true).unwrap();
        assert_eq!(
            seen.borrow().last().unwrap(),
            &["issue", "close", "5", "--repo=acme/app"]
        );
    }

    #[test]
    fn says_why_there_is_no_pull_request() {
        let none = |args: &[&str], _: &Path, _: bool| -> Out {
            if args[0] == "auth" {
                return Ok(String::new());
            }
            Err(GitError {
                message: "Command failed".into(),
                stderr: "no pull requests found for branch \"feat/x\"".into(),
                ..GitError::default()
            })
        };
        let g = git("https://github.com/acme/app");
        assert_eq!(
            pr_view(&g, &none, Path::new("/r")).unwrap(),
            PrLookup {
                gh: GhState::Ready,
                pr: None
            }
        );
        let missing = |_: &[&str], _: &Path, _: bool| -> Out {
            Err(GitError::new("spawn gh: No such file or directory"))
        };
        assert_eq!(
            pr_view(&g, &missing, Path::new("/r")).unwrap().gh,
            GhState::Missing
        );
        let out = |_: &[&str], _: &Path, _: bool| -> Out {
            Err(GitError {
                message: "Command failed".into(),
                stderr: "You are not logged into any GitHub hosts.".into(),
                ..GitError::default()
            })
        };
        assert_eq!(
            issue_list(&g, &out, Path::new("/r"), false, false)
                .unwrap()
                .gh,
            GhState::SignedOut
        );
        let called = RefCell::new(false);
        let gh = |_: &[&str], _: &Path, _: bool| -> Out {
            *called.borrow_mut() = true;
            Ok(String::new())
        };
        let lab = git("https://gitlab.com/acme/app.git");
        assert_eq!(
            pr_view(&lab, &gh, Path::new("/r")).unwrap().gh,
            GhState::NotGithub
        );
        assert!(!*called.borrow(), "gh is never asked about a GitLab remote");
    }
}

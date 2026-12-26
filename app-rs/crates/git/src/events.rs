//! What happened in a repository on GitHub, for jobs that start from it (#284): pull requests
//! opened or pushed to, checks that failed, issues opened or labelled. Asked through the user's
//! own `gh api` (argument lists, github.com only), so no address of ours has to be reachable.
//! Each event carries a key that names it for good; what was already seen is the caller's
//! (the schedule crate's) to know. Answers are trimmed by gh's `--jq` and parsed here.

use std::path::Path;
use wraithgrid_i18n::t;

use serde_json::Value;

use crate::checks::{failed_checks_message, read_failed, LOG_CHARS_MAX};
use crate::git::pick_remote;
use crate::review::{gh_error, github_repo, line, parse_check, text, time, CheckState, PrCheck};
use crate::review::{GH_NAME_MAX, GH_TITLE_MAX};
use crate::runner::{GitError, GitRunner};

const PER_PAGE: usize = 100;
/// Pages read at one look: 500 changed pull requests, issues or issue events.
const PAGES_MAX: usize = 5;

/// Something that happened. Its texts are other people's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoEvent {
    /// Names this event for good: `pr:12:<commit>`, `issue:7`, `label:<event id>`, `check:<id>`.
    pub key: String,
    /// What its keys start with when one thing can have several (a pull request's pushes).
    pub group: String,
    /// Grows with newer things: the number, the event's id; 0 for a check (it has `at`).
    pub order: u64,
    /// When, as GitHub says it.
    pub at: String,
    /// `opened`, `updated`, `labelled` or `failed`.
    pub action: String,
    /// 0: none (a check on a branch).
    pub number: u64,
    pub title: String,
    /// The branch it is on, and the one a pull request goes into.
    pub branch: String,
    pub base: String,
    pub author: String,
    /// Who did it, when that isn't the author (who set the label).
    pub actor: String,
    pub labels: Vec<String>,
    /// `open`, `closed`, `merged`, or empty.
    pub state: String,
    pub link: String,
    pub check: String,
    pub check_link: String,
    pub commit: String,
    /// It is on the repository's own branch, where only people with write access can push.
    pub own_branch: bool,
}

/// One look at a repository, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Polled {
    pub events: Vec<RepoEvent>,
    /// The newest change's time: the next look reads back to it.
    pub newest: String,
    /// More happened since the last look than is read at once: the oldest are not in it.
    pub cut: bool,
}

/// `owner/repo` of the folder's remote, or why there is none to ask.
pub fn repo_of_folder(run: &dyn GitRunner, cwd: &Path) -> Result<String, String> {
    let remote = pick_remote(run, cwd)
        .map_err(|e| e.first_line())?
        .ok_or("This repository has no remote.")?;
    let url = run
        .run(&["remote", "get-url", &remote], cwd, false)
        .map_err(|e| e.first_line())?;
    github_repo(&url).ok_or_else(|| t!("The project's remote is not on github.com.").into())
}

fn api_error(e: &GitError) -> String {
    if e.stderr.contains("gh auth login") {
        return t!("gh is not signed in.").into();
    }
    gh_error(e)
}

fn api(gh: &dyn GitRunner, cwd: &Path, path: &str, jq: &str) -> Result<String, String> {
    gh.run(
        &["api", "--hostname=github.com", path, "--jq", jq],
        cwd,
        false,
    )
    .map_err(|e| api_error(&e))
}

/// Reads pages until one ends before `since` (the last look's `newest`; empty: every page).
fn pages(
    gh: &dyn GitRunner,
    cwd: &Path,
    path: &str,
    jq: &str,
    since: &str,
    event: impl Fn(&Value) -> Option<RepoEvent>,
) -> Result<Polled, String> {
    let mut out = Polled {
        cut: !since.is_empty(),
        ..Polled::default()
    };
    for page in 1..=PAGES_MAX {
        let answer = api(
            gh,
            cwd,
            &format!("{path}&per_page={PER_PAGE}&page={page}"),
            jq,
        )?;
        let rows: Value =
            serde_json::from_str(&answer).map_err(|_| t!("gh's answer could not be read."))?;
        let rows = rows.as_array().ok_or(t!("gh's answer is not a list."))?;
        let stamp = |r: Option<&Value>| r.map(|r| time(r, "at")).unwrap_or_default();
        if page == 1 {
            out.newest = stamp(rows.first());
        }
        out.events.extend(rows.iter().filter_map(&event));
        if rows.len() < PER_PAGE || (!since.is_empty() && stamp(rows.last()).as_str() < since) {
            out.cut = false;
            break;
        }
    }
    if out.newest.as_str() < since {
        out.newest = since.into();
    }
    Ok(out)
}

fn name(v: &Value, key: &str) -> String {
    line(text(v, key), GH_NAME_MAX)
}

fn names(v: &Value, key: &str) -> Vec<String> {
    v[key]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(|s| line(s, GH_NAME_MAX))
        .collect()
}

/// A commit id, or None for anything else (it becomes part of a key and a link).
fn sha(s: &str) -> Option<String> {
    ((7..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.into())
}

fn pr_link(repo: &str, number: u64) -> String {
    format!("https://github.com/{repo}/pull/{number}")
}

const PULLS_JQ: &str = "[.[]|{number,title,at:.updated_at,author:.user.login,head:.head.ref,sha:.head.sha,base:.base.ref,labels:[.labels[].name],state:(if .merged_at then \"merged\" else .state end)}]";

/// Pull requests by last change, each as the event of its newest commit. `opened` is the
/// caller's to correct: only it knows which ones it has seen before.
pub fn poll_pulls(
    gh: &dyn GitRunner,
    cwd: &Path,
    repo: &str,
    since: &str,
) -> Result<Polled, String> {
    let path = format!("repos/{repo}/pulls?state=all&sort=updated&direction=desc");
    pages(gh, cwd, &path, PULLS_JQ, since, |r| {
        let number = r["number"].as_u64()?;
        let commit = sha(text(r, "sha"))?;
        Some(RepoEvent {
            key: format!("pr:{number}:{commit}"),
            group: format!("pr:{number}:"),
            order: number,
            at: time(r, "at"),
            action: "opened".into(),
            number,
            title: line(text(r, "title"), GH_TITLE_MAX),
            branch: name(r, "head"),
            base: name(r, "base"),
            author: name(r, "author"),
            labels: names(r, "labels"),
            state: name(r, "state"),
            link: pr_link(repo, number),
            commit,
            ..RepoEvent::default()
        })
    })
}

const ISSUES_JQ: &str = "[.[]|{number,title,at:.created_at,author:.user.login,labels:[.labels[].name],state,pr:(.pull_request!=null)}]";

fn issue(repo: &str, r: &Value) -> Option<RepoEvent> {
    // GitHub lists pull requests among the issues.
    if r["pr"].as_bool() != Some(false) {
        return None;
    }
    let number = r["number"].as_u64()?;
    Some(RepoEvent {
        key: format!("issue:{number}"),
        order: number,
        at: time(r, "at"),
        action: "opened".into(),
        number,
        title: line(text(r, "title"), GH_TITLE_MAX),
        author: name(r, "author"),
        labels: names(r, "labels"),
        state: name(r, "state"),
        link: format!("https://github.com/{repo}/issues/{number}"),
        ..RepoEvent::default()
    })
}

/// Issues, newest first.
pub fn poll_issues(
    gh: &dyn GitRunner,
    cwd: &Path,
    repo: &str,
    since: &str,
) -> Result<Polled, String> {
    let path = format!("repos/{repo}/issues?state=all&sort=created&direction=desc");
    pages(gh, cwd, &path, ISSUES_JQ, since, |r| issue(repo, r))
}

const LABELLED_JQ: &str = "[.[]|{at:.created_at,event,id,actor:.actor.login,label:.label.name,number:.issue.number,title:.issue.title,author:.issue.user.login,state:.issue.state,pr:(.issue.pull_request!=null)}]";

/// Labels put on issues, newest first; an issue opened with a label is one too. `labels` holds
/// the label set, `actor` who set it.
pub fn poll_labelled(
    gh: &dyn GitRunner,
    cwd: &Path,
    repo: &str,
    since: &str,
) -> Result<Polled, String> {
    let path = format!("repos/{repo}/issues/events?");
    pages(gh, cwd, &path, LABELLED_JQ, since, |r| {
        if text(r, "event") != "labeled" {
            return None;
        }
        let id = r["id"].as_u64()?;
        Some(RepoEvent {
            key: format!("label:{id}"),
            order: id,
            action: "labelled".into(),
            actor: name(r, "actor"),
            labels: vec![name(r, "label")],
            ..issue(repo, r)?
        })
    })
}

/// Pages of 50 pull requests or 50 commits, newest first, with their checks.
const PR_CHECKS: &str = "query($owner:String!,$name:String!,$after:String){repository(owner:$owner,name:$name){list:pullRequests(states:OPEN,first:50,after:$after,orderBy:{field:UPDATED_AT,direction:DESC}){pageInfo{hasNextPage endCursor} nodes{number title updatedAt headRefName baseRefName author{login} labels(first:20){nodes{name}} commits(last:1){nodes{commit{...C}}}}}}} ";
const COMMIT_CHECKS: &str = "query($owner:String!,$name:String!,$after:String){repository(owner:$owner,name:$name){on:defaultBranchRef{name target{...on Commit{history(first:50,after:$after){pageInfo{hasNextPage endCursor} nodes{...C}}}}}}} ";
const CHECKS: &str = "fragment C on Commit{oid messageHeadline author{user{login}} statusCheckRollup{contexts(first:100){nodes{__typename ...on CheckRun{databaseId name status conclusion completedAt detailsUrl} ...on StatusContext{context state targetUrl createdAt}}}}}";
/// Branches with the newest commits whose names hold `$find`.
const BRANCHES: &str = "query($owner:String!,$name:String!,$find:String!){repository(owner:$owner,name:$name){refs(refPrefix:\"refs/heads/\",query:$find,first:50,orderBy:{field:TAG_COMMIT_DATE,direction:DESC}){nodes{name}}}}";
/// Branches a `*` is looked up as, the newest first.
const BRANCHES_MAX: usize = 10;

/// Asks GraphQL with these variables; the answer's `repository`.
fn graphql(
    gh: &dyn GitRunner,
    cwd: &Path,
    query: &str,
    repo: &str,
    variables: &[(&str, &str)],
) -> Result<Value, String> {
    let (owner, name) = repo.split_once('/').ok_or(t!("Not a repository."))?;
    let mut args = vec![
        "api".to_string(),
        "graphql".into(),
        "--hostname=github.com".into(),
    ];
    // `-f`, never `-F`: that reads a file for a value like `@name`.
    for (k, v) in [("query", query), ("owner", owner), ("name", name)]
        .iter()
        .chain(variables)
    {
        args.extend(["-f".into(), format!("{k}={v}")]);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let answer = gh.run(&args, cwd, true).map_err(|e| api_error(&e))?;
    let mut v: Value =
        serde_json::from_str(&answer).map_err(|_| t!("gh's answer could not be read."))?;
    let r = v["data"]["repository"].take();
    if r.is_object() {
        Ok(r)
    } else {
        Err(t!("gh's answer has no repository.").into())
    }
}

fn nodes(v: &Value) -> &[Value] {
    v["nodes"].as_array().map(Vec::as_slice).unwrap_or_default()
}

/// Failed checks of the open pull requests, and of the newest commits on `branches` (comma
/// separated, `*` allowed; empty: the default branch). Reads back until nothing was checked
/// or changed since `since`; `newest` is by GitHub's clock, never a commit's own date.
pub fn poll_checks(
    gh: &dyn GitRunner,
    cwd: &Path,
    repo: &str,
    branches: &str,
    since: &str,
) -> Result<Polled, String> {
    let mut out = Polled::default();
    let query = format!("{PR_CHECKS}{CHECKS}");
    check_pages(gh, cwd, &query, repo, since, "/list", &mut out, |_, pr| {
        let Some(number) = pr["number"].as_u64() else {
            return vec![];
        };
        let of = RepoEvent {
            number,
            title: line(text(pr, "title"), GH_TITLE_MAX),
            branch: name(pr, "headRefName"),
            base: name(pr, "baseRefName"),
            author: name(&pr["author"], "login"),
            labels: nodes(&pr["labels"])
                .iter()
                .map(|l| name(l, "name"))
                .collect(),
            state: "open".into(),
            link: pr_link(repo, number),
            ..RepoEvent::default()
        };
        nodes(&pr["commits"])
            .iter()
            .map(|c| (of.clone(), c["commit"].clone()))
            .collect()
    })?;
    let on = "/on/target/history";
    for branch in branch_names(gh, cwd, repo, branches)? {
        let mut query = format!("{COMMIT_CHECKS}{CHECKS}");
        if let Some(b) = &branch {
            // A name goes in as a JSON string, which is GraphQL's too.
            let full = Value::from(format!("refs/heads/{b}")).to_string();
            query = query.replace("defaultBranchRef", &format!("ref(qualifiedName:{full})"));
        }
        check_pages(gh, cwd, &query, repo, since, on, &mut out, |r, commit| {
            let link = sha(text(commit, "oid"))
                .map(|s| format!("https://github.com/{repo}/commit/{s}"))
                .unwrap_or_default();
            let of = RepoEvent {
                title: line(text(commit, "messageHeadline"), GH_TITLE_MAX),
                branch: name(&r["on"], "name"),
                author: name(&commit["author"]["user"], "login"),
                link,
                own_branch: true,
                ..RepoEvent::default()
            };
            vec![(of, commit.clone())]
        })?;
    }
    if out.newest.as_str() < since {
        out.newest = since.into();
    }
    // Several lists put together: newest first again.
    out.events.sort_by(|a, b| b.at.cmp(&a.at));
    Ok(out)
}

/// The branches of a filter; None: the default one.
fn branch_names(
    gh: &dyn GitRunner,
    cwd: &Path,
    repo: &str,
    filter: &str,
) -> Result<Vec<Option<String>>, String> {
    let mut out: Vec<Option<String>> = vec![];
    for entry in filter.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let found = if entry.contains(['*', '?']) {
            // The longest plain part narrows the list; the pattern decides.
            let find = entry
                .split(['*', '?'])
                .max_by_key(|p| p.len())
                .unwrap_or("");
            let r = graphql(gh, cwd, BRANCHES, repo, &[("find", find)])?;
            nodes(&r["refs"])
                .iter()
                .map(|n| text(n, "name"))
                .filter(|n| crate::setup::glob_match(entry, n))
                .take(BRANCHES_MAX)
                .map(|n| Some(n.to_string()))
                .collect()
        } else {
            vec![Some(entry.to_string())]
        };
        for b in found {
            if !out.contains(&b) {
                out.push(b);
            }
        }
    }
    if filter.split(',').all(|e| e.trim().is_empty()) {
        out.push(None);
    }
    Ok(out)
}

/// Reads one list page by page into `out`: `at` points to it in the answer, `of` gives the
/// commits of one of its rows, each with what is known of it.
#[allow(clippy::too_many_arguments)]
fn check_pages(
    gh: &dyn GitRunner,
    cwd: &Path,
    query: &str,
    repo: &str,
    since: &str,
    at: &str,
    out: &mut Polled,
    of: impl Fn(&Value, &Value) -> Vec<(RepoEvent, Value)>,
) -> Result<(), String> {
    let mut after = String::new();
    for _ in 0..PAGES_MAX {
        let cursor = [("after", after.as_str())];
        let variables = if after.is_empty() { &[][..] } else { &cursor };
        let r = graphql(gh, cwd, query, repo, variables)?;
        // No such branch (yet): nothing on it.
        let Some(list) = r.pointer(at) else {
            return Ok(());
        };
        let mut newest = String::new();
        for row in nodes(list) {
            newest = newest.max(time(row, "updatedAt"));
            for (of, commit) in of(&r, row) {
                let checks = &commit["statusCheckRollup"]["contexts"];
                for c in nodes(checks) {
                    newest = newest.max(time(c, "completedAt")).max(time(c, "createdAt"));
                }
                for e in failed(&commit, &of) {
                    // A commit can be in several lists: its check counts once.
                    if !out.events.iter().any(|x| x.key == e.key) {
                        out.events.push(e);
                    }
                }
            }
        }
        // As old as the last look: that look read what comes after it.
        let old = newest.as_str() <= since;
        out.newest = std::mem::take(&mut out.newest).max(newest);
        after = text(&list["pageInfo"], "endCursor").to_string();
        // The first look needs no more than what may still change.
        if old || since.is_empty() || after.is_empty() || list["pageInfo"]["hasNextPage"] != true {
            return Ok(());
        }
    }
    out.cut = true;
    Ok(())
}

/// What failed in a check, with the end of its log, as #273 writes it for a chat. Asks GitHub
/// for the log; says why when there is none.
pub fn failed_check_text(
    gh: &dyn GitRunner,
    cwd: &Path,
    repo: &str,
    about: &str,
    check: &str,
    link: &str,
) -> String {
    let check = PrCheck {
        name: check.into(),
        state: CheckState::Fail,
        url: (!link.is_empty()).then(|| link.to_string()),
    };
    let read = read_failed(gh, cwd, repo, &check, LOG_CHARS_MAX);
    failed_checks_message(about, &[read])
}

/// The failed checks of one commit, each as `of` with the check in it.
fn failed(commit: &Value, of: &RepoEvent) -> Vec<RepoEvent> {
    let Some(oid) = sha(text(commit, "oid")) else {
        return vec![];
    };
    let all = commit["statusCheckRollup"]["contexts"]["nodes"].as_array();
    all.map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|c| {
            let check = parse_check(c);
            // Cancelled or waiting for a person is no failure to act on.
            let stopped = matches!(text(c, "conclusion"), "CANCELLED" | "ACTION_REQUIRED");
            if check.state != CheckState::Fail || stopped || check.name.is_empty() {
                return None;
            }
            let (key, at) = match c["databaseId"].as_u64() {
                // A rerun has a new id: it failed again.
                Some(id) => (format!("check:{id}"), time(c, "completedAt")),
                None => (format!("status:{oid}:{}", check.name), time(c, "createdAt")),
            };
            Some(RepoEvent {
                key,
                at,
                action: "failed".into(),
                check: check.name,
                check_link: check.url.unwrap_or_default(),
                commit: oid.clone(),
                ..of.clone()
            })
        })
        .collect()
}

/// Whether this person can push to the repository. An app (`dependabot[bot]`) can't be asked
/// about: no. An error means GitHub didn't say, which is not a yes.
pub fn has_write(gh: &dyn GitRunner, cwd: &Path, repo: &str, login: &str) -> Result<bool, String> {
    let plain = (1..=100).contains(&login.len())
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    if !plain {
        return Ok(false);
    }
    let path = format!("repos/{repo}/collaborators/{login}/permission");
    match gh.run(
        &["api", "--hostname=github.com", &path, "--jq", ".permission"],
        cwd,
        false,
    ) {
        Ok(p) => Ok(matches!(p.trim(), "admin" | "maintain" | "write")),
        // A deleted account.
        Err(e) if e.stderr.contains("HTTP 404") && e.stderr.contains("is not a user") => Ok(false),
        Err(e) if e.stderr.contains("HTTP 403") && e.stderr.contains("push access") => Err(
            "GitHub only tells people who can push to this repository who has write access.".into(),
        ),
        Err(e) => Err(api_error(&e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    fn err(stderr: &str) -> GitError {
        GitError {
            message: "Command failed".into(),
            stderr: stderr.into(),
            ..GitError::default()
        }
    }

    #[test]
    fn a_pull_request_is_an_event_of_its_newest_commit() {
        let asked = RefCell::new(vec![]);
        let gh = |args: &[&str], _: &Path, _: bool| {
            asked.borrow_mut().push(args.join(" "));
            Ok(json!([{ "number": 12, "title": "Fix\nlogin", "at": "2026-12-24T10:00:00Z", "author": "ann",
                "head": "fix", "sha": "abcdef1234", "base": "main", "labels": ["bug"], "state": "open" },
                { "number": 11, "title": "x", "sha": "not a sha; rm" }])
            .to_string())
        };
        let p = poll_pulls(&gh, Path::new("."), "o/r", "").unwrap();
        assert_eq!(p.newest, "2026-12-24T10:00:00Z");
        assert_eq!(p.events.len(), 1);
        let e = &p.events[0];
        assert_eq!((e.key.as_str(), e.order), ("pr:12:abcdef1234", 12));
        assert_eq!((e.title.as_str(), e.base.as_str()), ("Fix login", "main"));
        assert_eq!(e.link, "https://github.com/o/r/pull/12");
        assert_eq!(asked.borrow().len(), 1);
        assert!(asked.borrow()[0].contains("repos/o/r/pulls?state=all&sort=updated"));
    }

    #[test]
    fn reads_back_to_the_last_look_and_no_further() {
        let asked = RefCell::new(0);
        let page = |hour: usize| {
            let rows: Vec<Value> = (0..PER_PAGE)
                .map(|i| json!({ "number": hour * 1000 + i, "at": format!("2026-12-24T{hour:02}:00:00Z"), "pr": false }))
                .collect();
            Value::from(rows).to_string()
        };
        let gh = |_: &[&str], _: &Path, _: bool| {
            *asked.borrow_mut() += 1;
            Ok(page(20 - *asked.borrow()))
        };
        let p = poll_issues(&gh, Path::new("."), "o/r", "2026-12-24T19:00:00Z").unwrap();
        // The first page ends at 19:00 itself: something else of that second may follow.
        assert_eq!((*asked.borrow(), p.events.len()), (2, 200));
        assert!(!p.cut);
        *asked.borrow_mut() = 0;
        let old = "2026-12-01T00:00:00Z";
        assert!(poll_issues(&gh, Path::new("."), "o/r", old).unwrap().cut);
        *asked.borrow_mut() = 0;
        poll_issues(&gh, Path::new("."), "o/r", "").unwrap();
        assert_eq!(*asked.borrow(), PAGES_MAX);
    }

    #[test]
    fn labels_on_issues_only() {
        let gh = |_: &[&str], _: &Path, _: bool| {
            Ok(json!([
                { "event": "labeled", "id": 9, "at": "2026-12-24T10:00:00Z", "actor": "bo", "label": "ai", "number": 7, "title": "t", "author": "eve", "state": "open", "pr": false },
                { "event": "labeled", "id": 8, "label": "ai", "number": 6, "pr": true },
                { "event": "closed", "id": 7, "number": 7, "pr": false }
            ])
            .to_string())
        };
        let p = poll_labelled(&gh, Path::new("."), "o/r", "").unwrap();
        assert_eq!(p.events.len(), 1);
        let e = &p.events[0];
        assert_eq!((e.key.as_str(), e.action.as_str()), ("label:9", "labelled"));
        assert_eq!((e.author.as_str(), e.actor.as_str()), ("eve", "bo"));
        assert_eq!(e.labels, ["ai"]);
    }

    fn check_run(id: u64, name: &str, conclusion: &str, at: &str) -> Value {
        json!({ "__typename": "CheckRun", "databaseId": id, "name": name, "status": "COMPLETED",
            "conclusion": conclusion, "completedAt": at, "detailsUrl": "https://ci.example/2" })
    }

    fn commit(nodes: Value) -> Value {
        json!({ "oid": "abcdef1", "messageHeadline": "m", "committedDate": "2099-01-01T00:00:00Z",
            "author": { "user": { "login": "ann" } }, "statusCheckRollup": { "contexts": { "nodes": nodes } } })
    }

    fn repository(v: Value) -> Result<String, GitError> {
        Ok(json!({ "data": { "repository": v } }).to_string())
    }

    #[test]
    fn failed_checks_of_pull_requests_and_the_branch_once_each() {
        let at = "2026-12-24T10:00:00Z";
        let shared = commit(json!([
            check_run(1, "test", "FAILURE", at),
            check_run(2, "lint", "SUCCESS", at),
            check_run(3, "slow", "CANCELLED", at),
            { "__typename": "CheckRun", "databaseId": 4, "name": "later", "status": "IN_PROGRESS" },
            { "__typename": "StatusContext", "context": "ci/x", "state": "ERROR", "createdAt": "2026-12-24T10:00:01Z", "targetUrl": "http://plain" }
        ]));
        let gh = |args: &[&str], _: &Path, _: bool| {
            if args.iter().any(|a| a.contains("pullRequests")) {
                return repository(
                    json!({ "list": { "nodes": [{ "number": 5, "title": "T", "headRefName": "fix",
                    "baseRefName": "main", "author": { "login": "eve" }, "commits": { "nodes": [{ "commit": shared }] } }] } }),
                );
            }
            let deploy = commit(json!([check_run(
                9,
                "deploy",
                "TIMED_OUT",
                "2026-12-24T09:00:00Z"
            )]));
            repository(
                json!({ "on": { "name": "main", "target": { "history": { "nodes": [shared, deploy] } } } }),
            )
        };
        let p = poll_checks(&gh, Path::new("."), "o/r", "", "").unwrap();
        let keys: Vec<&str> = p.events.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["status:abcdef1:ci/x", "check:1", "check:9"]);
        // GitHub's clock, not the committer's.
        assert_eq!(p.newest, "2026-12-24T10:00:01Z");
        assert!(!p.events[1].own_branch && p.events[1].number == 5);
        assert_eq!(p.events[0].check_link, "");
        let main = &p.events[2];
        assert!(main.own_branch && main.branch == "main" && main.check == "deploy");
        assert_eq!(main.link, "https://github.com/o/r/commit/abcdef1");
        let none =
            |_: &[&str], _: &Path, _: bool| Ok("{\"data\":{\"repository\":null}}".to_string());
        assert!(poll_checks(&none, Path::new("."), "o/r", "", "").is_err());
    }

    #[test]
    fn every_branch_of_the_filter_is_asked_and_far_enough_back() {
        let asked = RefCell::new(vec![]);
        let gh = |args: &[&str], _: &Path, _: bool| {
            let line = args.join(" ");
            if line.contains("pullRequests") {
                return repository(json!({ "list": { "nodes": [] } }));
            }
            if line.contains("refs(refPrefix") {
                assert!(line.contains("find=release/"));
                return repository(
                    json!({ "refs": { "nodes": [{ "name": "release/2" }, { "name": "old/release/1" }] } }),
                );
            }
            let branch = line
                .split("refs/heads/")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .to_string();
            // `develop` was pushed to a lot since: its second page still has something new.
            let page = if line.contains("after=c1") { 2 } else { 1 };
            asked.borrow_mut().push(format!("{branch} {page}"));
            let (id, at) = match (branch.as_str(), page) {
                ("develop", 1) => (1, "2026-12-24T10:00:00Z"),
                ("develop", _) => (2, "2026-12-22T10:00:00Z"),
                _ => (3, "2026-12-01T10:00:00Z"),
            };
            let row = commit(json!([check_run(id, "test", "FAILURE", at)]));
            repository(json!({ "on": { "name": branch, "target": { "history": {
                "pageInfo": { "hasNextPage": page == 1, "endCursor": "c1" }, "nodes": [row] } } } }))
        };
        let since = "2026-12-20T00:00:00Z";
        let p = poll_checks(&gh, Path::new("."), "o/r", "develop, release/*", since).unwrap();
        assert_eq!(*asked.borrow(), ["develop 1", "develop 2", "release/2 1"]);
        assert_eq!(p.events.len(), 3);
        assert!(!p.cut);
    }

    #[test]
    fn a_failed_check_without_a_log_still_says_what_failed() {
        let gh = |_: &[&str], _: &Path, _: bool| panic!("nothing to ask");
        let s = failed_check_text(&gh, Path::new("."), "o/r", "main", "ci/x", "https://ci/1");
        assert!(s.contains("ci/x") && s.contains("https://ci/1"));
    }

    #[test]
    fn write_access_is_a_clear_yes_or_not_at_all() {
        let ask = |answer: Result<&str, &str>, login: &str| {
            let gh = |_: &[&str], _: &Path, _: bool| match answer {
                Ok(s) => Ok(s.to_string()),
                Err(e) => Err(err(e)),
            };
            has_write(&gh, Path::new("."), "o/r", login)
        };
        assert_eq!(ask(Ok("admin\n"), "ann"), Ok(true));
        assert_eq!(ask(Ok("write\n"), "ann"), Ok(true));
        assert_eq!(ask(Ok("read\n"), "ann"), Ok(false));
        assert_eq!(ask(Ok("admin"), "dependabot[bot]"), Ok(false));
        assert_eq!(ask(Ok("admin"), "../../user"), Ok(false));
        assert_eq!(ask(Ok("admin"), ""), Ok(false));
        assert_eq!(
            ask(Err("gh: ghost is not a user (HTTP 404)"), "ghost"),
            Ok(false)
        );
        assert!(
            ask(Err("gh: Must have push access to view (HTTP 403)"), "ann")
                .unwrap_err()
                .contains("write access")
        );
        assert!(ask(Err("dial tcp: no route"), "ann").is_err());
        assert_eq!(
            ask(Err("To get started, please run:  gh auth login"), "ann"),
            Err("gh is not signed in.".into())
        );
    }

    #[test]
    fn the_folders_repository() {
        let git = |url: &'static str| {
            move |args: &[&str], _: &Path, _: bool| {
                Ok(if args.contains(&"get-url") {
                    url
                } else {
                    "origin\n"
                }
                .to_string())
            }
        };
        let of = |url| repo_of_folder(&git(url), Path::new("."));
        assert_eq!(of("git@github.com:o/r.git\n"), Ok("o/r".into()));
        assert!(of("https://gitlab.com/o/r.git").is_err());
    }
}

//! Pull requests made in the app through GitHub's own `gh` CLI (port twin: `prDraft` /
//! `createPullRequest` in `src/main/git.ts`). `pr_draft` says whether gh can be used here and
//! fills the form (title from the last commit, body from the commits since the base, the
//! remote's branches with its default first); `create_pull_request` pushes the branch when it
//! has no upstream or unpushed commits, then runs `gh pr create`. gh runs as an argv array
//! through the same runner as git, never a shell; its output is only parsed for the PR link,
//! never logged (`gh auth status` prints part of the token). Only github.com remotes: GitLab
//! and the rest keep the compare page (`pull_request_link`).

use std::path::Path;
use wraithgrid_i18n::{t, tr};

use serde::Serialize;

use crate::git::{
    ahead_behind, current_branch, pick_remote, push_branch, DETACHED, REMOTE_URL, UPSTREAM_ARGS,
};
use crate::runner::{GitCli, GitError, GitRunner};

pub const PR_TITLE_MAX: usize = 256;
/// GitHub's own limit for a pull request body.
pub const PR_BODY_MAX: usize = 65_536;
/// Commit subjects put in the body, at most.
pub const PR_COMMITS_MAX: usize = 50;

/// Whether `gh` can make the pull request: else the app opens the compare page, saying why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum GhState {
    Ready,
    /// gh is not installed (or not on PATH).
    Missing,
    /// `gh auth status` failed: not signed in (or it could not check).
    SignedOut,
    /// The remote is not on github.com (GitLab and others: the compare page, as before).
    NotGithub,
}

/// What the pull request form starts with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrDraft {
    pub gh: GhState,
    pub branch: String,
    /// The remote's default branch (or `main`/`master`), one of `bases`.
    pub base: String,
    /// The remote's branches but this one.
    pub bases: Vec<String>,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrRequest {
    pub title: String,
    pub body: String,
    pub base: String,
    pub draft: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrCreated {
    pub url: String,
    /// gh said this branch already had an open pull request (its link is `url`).
    pub existed: bool,
}

/// The runner for `gh`: never prompts, no colour or update notice. `path`: the PATH it is found
/// on (the login shell's, which a launcher-started app lacks).
pub fn gh_cli(path: Option<String>) -> GitCli {
    let mut env: Vec<(String, String)> = [
        ("GH_PROMPT_DISABLED", "1"),
        ("GH_NO_UPDATE_NOTIFIER", "1"),
        ("GH_SPINNER_DISABLED", "1"),
        ("NO_COLOR", "1"),
        ("CLICOLOR", "0"),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v.into()))
    .collect();
    if let Some(p) = path {
        env.push((if cfg!(windows) { "Path" } else { "PATH" }.into(), p));
    }
    GitCli {
        program: "gh".into(),
        env,
        ..GitCli::default()
    }
}

/// The web host of a remote URL (`github.com`, `gitlab.com`), or None for any other.
pub fn remote_host(remote_url: &str) -> Option<String> {
    REMOTE_URL
        .captures(remote_url.trim())
        .map(|m| m[1].to_string())
}

/// The remote's branch names from `for-each-ref --format=%(refname) refs/remotes/<remote>`,
/// without its HEAD and without `current`.
pub fn parse_remote_branches(out: &str, remote: &str, current: &str) -> Vec<String> {
    let prefix = format!("refs/remotes/{remote}/");
    out.lines()
        .filter_map(|l| l.trim().strip_prefix(&prefix))
        .filter(|b| !b.is_empty() && *b != "HEAD" && *b != current)
        .map(String::from)
        .collect()
}

/// The base a new pull request targets: the remote's HEAD (`symbolic-ref` output, e.g.
/// `refs/remotes/origin/main`) when listed, else `main`, `master`, or the first branch.
pub fn default_base(symbolic: &str, remote: &str, bases: &[String]) -> String {
    let head = symbolic
        .trim()
        .strip_prefix(&format!("refs/remotes/{remote}/"))
        .unwrap_or("");
    [head, "main", "master"]
        .into_iter()
        .find(|b| !b.is_empty() && bases.iter().any(|x| x == b))
        .map(String::from)
        .or_else(|| bases.first().cloned())
        .unwrap_or_else(|| "main".into())
}

/// The body the form starts with: the commit subjects since the base, oldest first, as a list.
pub fn pr_body(subjects: &str) -> String {
    subjects
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(PR_COMMITS_MAX)
        .map(|s| format!("- {s}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Why a title/body can't be sent, or None. One line of text for the title; no NUL anywhere.
pub fn pr_text_problem(title: &str, body: &str) -> Option<&'static str> {
    let t = title.trim();
    if t.is_empty() {
        return Some(t!("Give the pull request a title."));
    }
    if t.chars().count() > PR_TITLE_MAX || body.chars().count() > PR_BODY_MAX {
        return Some(t!("The title or description is too long."));
    }
    if t.chars().any(char::is_control) || body.contains('\0') {
        return Some(t!("The title can only be one line of text."));
    }
    None
}

/// `gh pr create`'s arguments. Every value in its own `--flag=value` word, so text starting
/// with `-` is never read as an option.
pub fn pr_create_args(req: &PrRequest) -> Vec<String> {
    let mut args = vec![
        "pr".to_string(),
        "create".into(),
        format!("--title={}", req.title.trim()),
        format!("--body={}", req.body),
        format!("--base={}", req.base),
    ];
    if req.draft {
        args.push("--draft".into());
    }
    args
}

/// The pull request link gh printed (the last `https://…/pull/N` word), if any.
pub fn parse_pr_url(out: &str) -> Option<String> {
    out.split_whitespace()
        .rev()
        .map(|w| w.trim_end_matches(['.', ',']))
        .find(|w| {
            w.starts_with("https://")
                && w.rsplit_once("/pull/")
                    .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(String::from)
}

/// gh's error as one line: its last line says what failed (earlier ones are warnings).
fn gh_error(e: &GitError) -> String {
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

/// The branch, remote and whether that remote is on github.com.
fn where_to(
    run: &dyn GitRunner,
    cwd: &Path,
) -> Result<Result<(String, String, bool), String>, GitError> {
    let Some(branch) = current_branch(run, cwd)? else {
        return Ok(Err(tr(DETACHED).into()));
    };
    let Some(remote) = pick_remote(run, cwd)? else {
        return Ok(Err(t!("This repository has no remote.").into()));
    };
    let url = run.run(&["remote", "get-url", &remote], cwd, false)?;
    let github = remote_host(&url).as_deref() == Some("github.com");
    Ok(Ok((branch, remote, github)))
}

fn remote_branches(run: &dyn GitRunner, cwd: &Path, remote: &str, branch: &str) -> Vec<String> {
    let refs = format!("refs/remotes/{remote}");
    run.run(&["for-each-ref", "--format=%(refname)", &refs], cwd, false)
        .map(|out| parse_remote_branches(&out, remote, branch))
        .unwrap_or_default()
}

/// Whether gh can make the pull request, and the form's starting values when it can.
pub fn pr_draft(run: &dyn GitRunner, gh: &dyn GitRunner, cwd: &Path) -> Result<PrDraft, String> {
    let draft = || -> Result<Result<PrDraft, String>, GitError> {
        let (branch, remote, github) = match where_to(run, cwd)? {
            Ok(w) => w,
            Err(e) => return Ok(Err(e)),
        };
        let mut d = PrDraft {
            gh: GhState::NotGithub,
            branch,
            base: String::new(),
            bases: vec![],
            title: String::new(),
            body: String::new(),
        };
        if !github {
            return Ok(Ok(d));
        }
        d.gh = match gh.run(&["auth", "status", "--hostname", "github.com"], cwd, false) {
            Ok(_) => GhState::Ready,
            Err(e) if e.spawn_failed() => GhState::Missing,
            Err(_) => GhState::SignedOut,
        };
        if d.gh != GhState::Ready {
            return Ok(Ok(d));
        }
        d.bases = remote_branches(run, cwd, &remote, &d.branch);
        let head = format!("refs/remotes/{remote}/HEAD");
        let symbolic = run
            .run(&["symbolic-ref", "--quiet", &head], cwd, false)
            .unwrap_or_default();
        d.base = default_base(&symbolic, &remote, &d.bases);
        d.title = run
            .run(&["log", "-1", "--format=%s"], cwd, false)
            .map(|s| s.trim().chars().take(PR_TITLE_MAX).collect())
            .unwrap_or_default();
        if d.title.is_empty() {
            d.title = d.branch.clone();
        }
        if d.bases.contains(&d.base) {
            let range = format!("refs/remotes/{remote}/{}..HEAD", d.base);
            let max = format!("--max-count={PR_COMMITS_MAX}");
            let args = [
                "log",
                "--format=%s",
                "--no-merges",
                "--reverse",
                &max,
                &range,
            ];
            d.body = pr_body(&run.run(&args, cwd, false).unwrap_or_default());
        }
        Ok(Ok(d))
    };
    draft().unwrap_or_else(|e| Err(e.first_line()))
}

/// Pushes the branch if the remote lacks some of it, then `gh pr create` in `cwd`. The base
/// must be one of the remote's branches as git lists them.
pub fn create_pull_request(
    run: &dyn GitRunner,
    gh: &dyn GitRunner,
    cwd: &Path,
    req: &PrRequest,
) -> Result<PrCreated, String> {
    if let Some(p) = pr_text_problem(&req.title, &req.body) {
        return Err(p.into());
    }
    let create = || -> Result<Result<PrCreated, String>, GitError> {
        let (branch, remote, github) = match where_to(run, cwd)? {
            Ok(w) => w,
            Err(e) => return Ok(Err(e)),
        };
        if !github {
            return Ok(Err(t!(
                "Pull requests are made in the app for GitHub remotes only."
            )
            .into()));
        }
        if !remote_branches(run, cwd, &remote, &branch).contains(&req.base) {
            return Ok(Err(t!(
                "{remote} has no branch {base}.",
                remote = remote,
                base = req.base
            )));
        }
        let unpushed = run.run(&UPSTREAM_ARGS, cwd, false).is_err()
            || ahead_behind(run, cwd).map_or(true, |(ahead, _)| ahead > 0);
        if unpushed {
            if let Err(e) = push_branch(run, cwd) {
                return Ok(Err(e));
            }
        }
        let args = pr_create_args(req);
        let argv: Vec<&str> = args.iter().map(String::as_str).collect();
        Ok(match gh.run(&argv, cwd, true) {
            Ok(out) => parse_pr_url(&out)
                .map(|url| PrCreated {
                    url,
                    existed: false,
                })
                .ok_or_else(|| t!("gh made no pull request link.").into()),
            // A second Create, or one made elsewhere: gh names the open one.
            Err(e) => match parse_pr_url(&e.stderr) {
                Some(url) if e.stderr.contains("already exists") => {
                    Ok(PrCreated { url, existed: true })
                }
                _ => Err(gh_error(&e)),
            },
        })
    };
    create().unwrap_or_else(|e| Err(e.first_line()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    type Out = Result<String, GitError>;

    fn req(title: &str, body: &str, draft: bool) -> PrRequest {
        PrRequest {
            title: title.into(),
            body: body.into(),
            base: "main".into(),
            draft,
        }
    }

    #[test]
    fn builds_gh_args_one_word_per_value_so_dashes_stay_text() {
        assert_eq!(
            pr_create_args(&req("  -x: fix  ", "--body\nline", true)),
            [
                "pr",
                "create",
                "--title=-x: fix",
                "--body=--body\nline",
                "--base=main",
                "--draft"
            ]
        );
        assert!(!pr_create_args(&req("t", "", false)).contains(&"--draft".to_string()));
    }

    #[test]
    fn finds_the_pr_link_in_gh_output_and_its_already_exists_error() {
        assert_eq!(
            parse_pr_url(
                "Creating pull request for feat into main\n\nhttps://github.com/acme/app/pull/12\n"
            )
            .as_deref(),
            Some("https://github.com/acme/app/pull/12")
        );
        assert_eq!(
            parse_pr_url("a pull request for branch \"feat\" into branch \"main\" already exists:\nhttps://github.com/acme/app/pull/3")
                .as_deref(),
            Some("https://github.com/acme/app/pull/3")
        );
        assert_eq!(parse_pr_url("https://github.com/acme/app/compare/x"), None);
        assert_eq!(parse_pr_url("https://github.com/acme/app/pull/"), None);
        assert_eq!(parse_pr_url(""), None);
    }

    #[test]
    fn lists_remote_branches_and_picks_the_default_base() {
        let out = "refs/remotes/origin/HEAD\nrefs/remotes/origin/dev\nrefs/remotes/origin/main\nrefs/remotes/origin/feat/x\nrefs/remotes/up/main\n";
        let b = parse_remote_branches(out, "origin", "feat/x");
        assert_eq!(b, ["dev", "main"]);
        assert_eq!(
            default_base("refs/remotes/origin/dev\n", "origin", &b),
            "dev"
        );
        assert_eq!(default_base("", "origin", &b), "main");
        assert_eq!(
            default_base("refs/remotes/origin/gone", "origin", &["x".into()]),
            "x"
        );
        assert_eq!(default_base("", "origin", &[]), "main");
    }

    #[test]
    fn body_lists_commit_subjects_capped() {
        assert_eq!(pr_body("feat: a\n\nfix: b\n"), "- feat: a\n- fix: b");
        assert_eq!(pr_body(""), "");
        let many = (0..80).map(|i| format!("c{i}\n")).collect::<String>();
        assert_eq!(pr_body(&many).lines().count(), PR_COMMITS_MAX);
    }

    #[test]
    fn checks_title_and_body() {
        assert!(pr_text_problem("  ", "").is_some());
        assert!(pr_text_problem("a\nb", "").is_some());
        assert!(pr_text_problem(&"x".repeat(PR_TITLE_MAX + 1), "").is_some());
        assert!(pr_text_problem("t", "a\0").is_some());
        assert_eq!(pr_text_problem("feat: x", "- a\n- b"), None);
    }

    #[test]
    fn says_why_gh_cant_be_used() {
        let git = |args: &[&str], _: &Path, _: bool| -> Out {
            Ok(match args[0] {
                "rev-parse" => "feat\n".into(),
                "remote" if args.len() == 1 => "origin\n".into(),
                "remote" => "git@github.com:acme/app.git\n".into(),
                _ => String::new(),
            })
        };
        let missing = |_: &[&str], _: &Path, _: bool| -> Out {
            Err(GitError::new("spawn gh: No such file or directory"))
        };
        let out = |_: &[&str], _: &Path, _: bool| -> Out {
            Err(GitError {
                message: "Command failed".into(),
                stderr: "You are not logged into any GitHub hosts.".into(),
                ..GitError::default()
            })
        };
        let d = pr_draft(&git, &missing, Path::new("/r")).unwrap();
        assert_eq!((d.gh, d.branch.as_str()), (GhState::Missing, "feat"));
        assert_eq!(
            pr_draft(&git, &out, Path::new("/r")).unwrap().gh,
            GhState::SignedOut
        );

        let gitlab = |args: &[&str], p: &Path, s: bool| -> Out {
            if args[0] == "remote" && args.len() > 1 {
                return Ok("https://gitlab.com/acme/app.git".into());
            }
            git(args, p, s)
        };
        let called = RefCell::new(false);
        let gh = |_: &[&str], _: &Path, _: bool| -> Out {
            *called.borrow_mut() = true;
            Ok(String::new())
        };
        assert_eq!(
            pr_draft(&gitlab, &gh, Path::new("/r")).unwrap().gh,
            GhState::NotGithub
        );
        assert!(!*called.borrow(), "gh is never asked about a GitLab remote");
    }

    #[test]
    fn creates_only_against_a_listed_base_and_pushes_first_when_needed() {
        let calls = RefCell::new(Vec::<String>::new());
        let git = |args: &[&str], _: &Path, _: bool| -> Out {
            calls.borrow_mut().push(args.join(" "));
            match args[0] {
                "rev-parse" if args.contains(&"@{u}") => Err(GitError::new("no upstream")),
                "rev-parse" => Ok("feat\n".into()),
                "remote" if args.len() == 1 => Ok("origin\n".into()),
                "remote" => Ok("https://github.com/acme/app\n".into()),
                "for-each-ref" => Ok("refs/remotes/origin/main\n".into()),
                _ => Ok(String::new()),
            }
        };
        let gh_args = RefCell::new(Vec::<String>::new());
        let gh = |args: &[&str], _: &Path, _: bool| -> Out {
            *gh_args.borrow_mut() = args.iter().map(|a| a.to_string()).collect();
            Ok("https://github.com/acme/app/pull/9\n".into())
        };
        let bad = PrRequest {
            base: "--exec=x".into(),
            ..req("t", "", false)
        };
        assert!(create_pull_request(&git, &gh, Path::new("/r"), &bad).is_err());
        assert!(gh_args.borrow().is_empty());

        let made = create_pull_request(&git, &gh, Path::new("/r"), &req("t", "b", true)).unwrap();
        assert_eq!(
            made,
            PrCreated {
                url: "https://github.com/acme/app/pull/9".into(),
                existed: false
            }
        );
        assert!(calls
            .borrow()
            .iter()
            .any(|c| c == "push --set-upstream origin feat"));
        assert_eq!(gh_args.borrow()[..2], ["pr", "create"]);
    }

    #[test]
    fn an_existing_pr_is_its_link_and_other_gh_errors_are_their_last_line() {
        let git = |args: &[&str], _: &Path, _: bool| -> Out {
            Ok(match args[0] {
                "rev-parse" => "feat\n".into(),
                "rev-list" => "0 0\n".into(),
                "remote" if args.len() == 1 => "origin\n".into(),
                "remote" => "git@github.com:acme/app.git\n".into(),
                "for-each-ref" => "refs/remotes/origin/main\n".into(),
                _ => String::new(),
            })
        };
        let exists = |_: &[&str], _: &Path, _: bool| -> Out {
            Err(GitError {
                message: "Command failed".into(),
                stderr: "a pull request for branch \"feat\" into branch \"main\" already exists:\nhttps://github.com/acme/app/pull/4\n".into(),
                ..GitError::default()
            })
        };
        let r = create_pull_request(&git, &exists, Path::new("/r"), &req("t", "", false));
        assert_eq!(
            r,
            Ok(PrCreated {
                url: "https://github.com/acme/app/pull/4".into(),
                existed: true
            })
        );
        let fails = |_: &[&str], _: &Path, _: bool| -> Out {
            Err(GitError {
                message: "Command failed".into(),
                stderr: "Warning: 1 uncommitted change\npull request create failed: GraphQL: No commits between main and feat\n".into(),
                ..GitError::default()
            })
        };
        assert_eq!(
            create_pull_request(&git, &fails, Path::new("/r"), &req("t", "", false)),
            Err("pull request create failed: GraphQL: No commits between main and feat".into())
        );
    }
}

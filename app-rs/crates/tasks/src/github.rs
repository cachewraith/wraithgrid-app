//! GitHub issues in the common list, through the user's own `gh` (crates/git): no token is ever
//! asked for or kept (DECISIONS, 2026-10-19).

use std::path::{Path, PathBuf};
use wraithgrid_i18n::t;

use wraithgrid_core::task_link::{TaskLink, TaskSource};
use wraithgrid_git::{
    issue_list, issue_set_closed, issue_view, issue_view_in, GhState, GitRunner, IssueRow,
    IssueView,
};

use crate::http::Fail;
use crate::{matching, when, Comment, Filter, Move, Query, Row, Stage, Status, Task, Tracker};

pub struct Github<R> {
    git: R,
    gh: R,
    cwd: PathBuf,
    /// `owner/repo` of a linked issue; None: the remote of `cwd`.
    repo: Option<String>,
}

impl<R: GitRunner> Github<R> {
    /// The issues of the repository in `cwd`.
    pub fn here(git: R, gh: R, cwd: &Path) -> Github<R> {
        Github {
            git,
            gh,
            cwd: cwd.to_path_buf(),
            repo: None,
        }
    }

    /// The repository of a chat's linked issue, whatever `cwd` is on now.
    pub fn of(link: &TaskLink, git: R, gh: R, cwd: &Path) -> Option<Github<R>> {
        let path = link.url.strip_prefix("https://github.com/")?;
        let mut parts = path.split('/');
        let (owner, name) = (parts.next()?, parts.next()?);
        let ok = |s: &str| {
            !s.is_empty()
                && !s.starts_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        };
        (ok(owner) && ok(name) && parts.next() == Some("issues")).then(|| Github {
            repo: Some(format!("{owner}/{name}")),
            ..Github::here(git, gh, cwd)
        })
    }

    fn view(&self, key: &str) -> Result<IssueView, Fail> {
        let n = number(key)?;
        match &self.repo {
            Some(repo) => issue_view_in(&self.gh, &self.cwd, repo, n),
            None => issue_view(&self.git, &self.gh, &self.cwd, n),
        }
        .map_err(Fail::Said)
    }
}

fn number(key: &str) -> Result<u64, Fail> {
    key.trim_start_matches('#')
        .parse()
        .ok()
        .filter(|n| *n > 0)
        .ok_or(Fail::NotFound)
}

/// Why gh has nothing for the list, and what to do.
pub fn note(gh: GhState) -> Option<&'static str> {
    match gh {
        GhState::Ready => None,
        GhState::Missing => Some("gh isn\u{2019}t installed, so issues can\u{2019}t be read here. Install it from cli.github.com."),
        GhState::SignedOut => Some("gh isn\u{2019}t signed in. Run gh auth login in a terminal, then Refresh."),
        GhState::NotGithub => Some(t!("This repository\u{2019}s remote isn\u{2019}t on GitHub, so there are no issues to read.")),
    }
}

fn status(closed: bool) -> Status {
    Status {
        name: if closed { "Closed" } else { "Open" }.into(),
        stage: if closed { Stage::Done } else { Stage::Todo },
    }
}

fn row(i: IssueRow, closed: bool) -> Row {
    Row {
        source: TaskSource::Github,
        key: format!("#{}", i.number),
        title: i.title,
        status: status(closed),
        who: i.author,
        labels: i.labels,
        updated: when(&i.updated_at),
        url: i.url,
    }
}

impl<R: GitRunner + Send> Tracker for Github<R> {
    /// gh gives the newest 50; the search looks through those.
    fn list(&self, q: &Query) -> Result<Vec<Row>, Fail> {
        // An issue here is open or closed, nothing between.
        if q.filter == Filter::Doing {
            return Ok(vec![]);
        }
        let closed = q.filter == Filter::Done;
        let found =
            issue_list(&self.git, &self.gh, &self.cwd, closed, q.mine).map_err(Fail::Said)?;
        if let Some(why) = note(found.gh) {
            return Err(Fail::Said(why.into()));
        }
        let rows = found.issues.into_iter().map(|i| row(i, closed)).collect();
        Ok(matching(rows, &q.text))
    }

    fn task(&self, key: &str) -> Result<Task, Fail> {
        let i = self.view(key)?;
        let comments = i
            .comments
            .iter()
            .map(|c| Comment {
                author: c.author.clone(),
                body: c.body.clone(),
                at: when(&c.at),
            })
            .collect();
        Ok(Task {
            body: i.body,
            author: i.author.clone(),
            comments,
            row: Row {
                source: TaskSource::Github,
                key: format!("#{}", i.number),
                title: i.title,
                status: status(i.closed),
                who: i.author,
                labels: i.labels,
                updated: None,
                url: i.url,
            },
        })
    }

    fn moves(&self, key: &str) -> Result<Vec<Move>, Fail> {
        let to = status(!self.view(key)?.closed);
        Ok(vec![Move {
            id: if to.stage == Stage::Done {
                "closed"
            } else {
                "open"
            }
            .into(),
            name: to.name,
            stage: to.stage,
        }])
    }

    fn set_status(&self, key: &str, to: &Move) -> Result<(), Fail> {
        let n = number(key)?;
        // Only a linked issue's status is changed, and a link names its repository.
        let repo = self.repo.as_deref().ok_or(Fail::NotFound)?;
        issue_set_closed(&self.gh, &self.cwd, repo, n, to.id == "closed").map_err(Fail::Said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use wraithgrid_git::GitError;

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Vec<String>>>);

    impl GitRunner for Fake {
        fn run(&self, args: &[&str], _: &Path, _: bool) -> Result<String, GitError> {
            self.0.lock().unwrap().push(args.join(" "));
            Ok(match (args[0], args.get(1).copied()) {
                ("remote", None) => "origin\n",
                ("remote", _) => "https://github.com/acme/app\n",
                ("rev-parse", _) => "main\n",
                ("issue", Some("list")) => {
                    r#"[{"number":7,"title":"Crash","labels":[{"name":"bug"}],"author":{"login":"dee"},"updatedAt":"2026-01-02T03:04:05Z","url":"https://github.com/acme/app/issues/7"},{"number":8,"title":"Docs"}]"#
                }
                ("issue", Some("view")) => {
                    r#"{"number":7,"title":"Crash","body":"B","state":"OPEN","author":{"login":"dee"},"url":"https://github.com/acme/app/issues/7"}"#
                }
                _ => "",
            }
            .into())
        }
    }

    #[test]
    fn issues_join_the_common_list() {
        let gh = Fake::default();
        let g = Github::here(Fake::default(), gh.clone(), Path::new("/r"));
        let q = |filter, mine| Query {
            text: "crash".into(),
            filter,
            mine,
            scope: None,
        };
        let rows = g.list(&q(Filter::Open, true)).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].key.as_str(), rows[0].status.stage),
            ("#7", Stage::Todo)
        );
        assert_eq!(rows[0].updated, Some(1_767_323_045_000));
        assert!(gh
            .0
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .ends_with("--assignee=@me"));
        assert!(g.list(&q(Filter::Doing, false)).unwrap().is_empty());
        let t = g.task("#7").unwrap();
        assert_eq!((t.body.as_str(), t.row.key.as_str()), ("B", "#7"));
        assert!(g.task("#x").is_err());
    }

    #[test]
    fn a_linked_issue_is_asked_of_its_own_repository() {
        let link = |url: &str| TaskLink {
            source: TaskSource::Github,
            key: "#7".into(),
            title: "Crash".into(),
            url: url.into(),
        };
        let gh = Fake::default();
        let of = |url: &str| Github::of(&link(url), Fake::default(), gh.clone(), Path::new("/r"));
        let g = of("https://github.com/other/repo/issues/7").unwrap();
        let m = g.moves("#7").unwrap();
        assert_eq!(m[0].name, "Closed");
        g.set_status("#7", &m[0]).unwrap();
        assert_eq!(
            gh.0.lock().unwrap().last().unwrap(),
            "issue close 7 --repo=other/repo"
        );
        for bad in [
            "https://gitlab.com/o/r/issues/7",
            "https://github.com/-o/r/issues/7",
            "https://github.com/o/r/pull/7",
        ] {
            assert!(of(bad).is_none(), "{bad}");
        }
    }
}

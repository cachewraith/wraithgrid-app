//! Jira's REST API: v3 on Jira Cloud (an email and an API token, text as ADF, the token-paged
//! `search/jql`) and v2 on a self-hosted Jira (a personal access token, text as wiki markup).
//! Request and answer shapes: Atlassian's `swagger-v3.v3.json` and the 9.17 REST reference.

use base64::Engine as _;
use serde_json::{json, Value};
use wraithgrid_core::task_link::{TaskScope, TaskSource};
use wraithgrid_secrets::Secret;

use crate::adf::{adf, wiki};
use crate::http::{common, Fail, Http, Request, Response};
use crate::{
    checked_key, issue_key, line, text, title, when, Comment, Filter, Move, Query, Row, Service,
    Stage, Status, Task, Tracker, BODY_MAX, COMMENTS_MAX, NAME_MAX, ROWS,
};

const ROW_FIELDS: [&str; 5] = ["summary", "status", "assignee", "labels", "updated"];

pub struct Jira {
    source: TaskSource,
    /// As `jira_base` gives it, without a last `/`.
    base: String,
    /// The whole header: never printed, so `Jira` has no `Debug`.
    auth: String,
    http: Http,
}

impl Jira {
    pub fn cloud(base: &str, email: &str, token: &Secret, http: Http) -> Jira {
        let both = format!("{email}:{}", token.expose());
        Jira {
            source: TaskSource::JiraCloud,
            base: base.to_string(),
            auth: format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(both)
            ),
            http,
        }
    }

    pub fn server(base: &str, token: &Secret, http: Http) -> Jira {
        Jira {
            source: TaskSource::JiraServer,
            base: base.to_string(),
            auth: format!("Bearer {}", token.expose()),
            http,
        }
    }

    fn cloudy(&self) -> bool {
        self.source == TaskSource::JiraCloud
    }

    fn send(&self, path: &str, body: Option<Value>) -> Result<Response, Fail> {
        let v = if self.cloudy() { 3 } else { 2 };
        let r = (self.http)(&Request {
            url: &format!("{}/rest/api/{v}/{path}", self.base),
            auth: &self.auth,
            body: body.map(|b| b.to_string()),
        })
        .map_err(Fail::Network)?;
        if let Some(f) = common(&r) {
            return Err(f);
        }
        match r.status {
            200..=299 => Ok(r),
            404 => Err(Fail::NotFound),
            _ => Err(said(&r.body)),
        }
    }

    fn ask(&self, path: &str, body: Option<Value>) -> Result<Value, Fail> {
        serde_json::from_str(&self.send(path, body)?.body).map_err(|_| Fail::NotIt)
    }

    /// Jira answers many requests with a bad token as if nobody were signed in: an empty list,
    /// "no such issue". So before believing that, ask who we are.
    fn doubted(&self, f: Fail) -> Fail {
        match self.me() {
            Err(real @ (Fail::Token | Fail::Captcha)) => real,
            _ => f,
        }
    }

    fn row(&self, v: &Value) -> Option<Row> {
        let key = issue_key(v["key"].as_str()?)?;
        let f = &v["fields"];
        let labels = f["labels"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        Some(Row {
            source: self.source,
            title: title(f["summary"].as_str().unwrap_or("")),
            status: Status {
                name: name(&f["status"], "name"),
                stage: stage(&f["status"]),
            },
            who: name(&f["assignee"], "displayName"),
            labels: labels
                .iter()
                .filter_map(Value::as_str)
                .take(10)
                .map(|l| line(l, NAME_MAX))
                .collect(),
            updated: f["updated"].as_str().and_then(when),
            url: format!("{}/browse/{key}", self.base),
            key,
        })
    }

    fn markdown(&self, v: &Value) -> String {
        let s = if self.cloudy() {
            adf(v)
        } else {
            wiki(v.as_str().unwrap_or(""))
        };
        text(&s, BODY_MAX)
    }
}

/// Jira's own words: `errorMessages`, then `errors` by field.
fn said(body: &str) -> Fail {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let list = v["errorMessages"].as_array().into_iter().flatten();
    let fields = v["errors"].as_object().into_iter().flat_map(|o| o.values());
    let words: Vec<&str> = list.chain(fields).filter_map(Value::as_str).collect();
    Fail::Said(if words.is_empty() {
        "the request was refused.".into()
    } else {
        line(&words.join(" "), 400)
    })
}

fn name(v: &Value, key: &str) -> String {
    line(v[key].as_str().unwrap_or(""), NAME_MAX)
}

/// By the status's category; its keys are Jira's own (`new`, `indeterminate`, `done`).
fn stage(status: &Value) -> Stage {
    match status["statusCategory"]["key"].as_str().unwrap_or("new") {
        "done" => Stage::Done,
        "new" | "undefined" => Stage::Todo,
        _ => Stage::Doing,
    }
}

/// The search as JQL. Its words keep only letters and digits: Jira's index holds nothing else,
/// and no quote or operator can then get out of the string they stand in.
fn jql(q: &Query) -> Result<String, Fail> {
    let mut all = vec![match q.filter {
        Filter::Open => "statusCategory != Done".to_string(),
        Filter::Doing => "statusCategory = \"In Progress\"".into(),
        Filter::Done => "statusCategory = Done".into(),
    }];
    if q.mine {
        all.push("assignee = currentUser()".into());
    }
    if let Some(p) = &q.scope {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(Fail::Said(
                "that project\u{2019}s key can\u{2019}t be used.".into(),
            ));
        }
        all.push(format!("project = \"{p}\""));
    }
    let clean: String = q
        .text
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    // Lower case: AND, OR and NOT are operators only in capitals.
    let words: Vec<String> = clean
        .split_whitespace()
        .take(8)
        .map(str::to_lowercase)
        .collect();
    if !words.is_empty() {
        all.push(format!("text ~ \"{}*\"", words.join(" ")));
    }
    Ok(format!("{} ORDER BY updated DESC", all.join(" AND ")))
}

/// `key` against the filters a search by key skips (Jira refuses `key = X` for one that isn't).
fn fits(r: &Row, q: &Query) -> bool {
    let stage = match q.filter {
        Filter::Open => r.status.stage != Stage::Done,
        Filter::Doing => r.status.stage == Stage::Doing,
        Filter::Done => r.status.stage == Stage::Done,
    };
    let project = r.key.rsplit_once('-').map(|(p, _)| p);
    stage && (q.scope.is_none() || q.scope.as_deref() == project)
}

impl Tracker for Jira {
    fn list(&self, q: &Query) -> Result<Vec<Row>, Fail> {
        if let (Some(key), false) = (issue_key(&q.text), q.mine) {
            return match self.task(&key) {
                Ok(t) => Ok(vec![t.row].into_iter().filter(|r| fits(r, q)).collect()),
                Err(Fail::NotFound) => Ok(vec![]),
                Err(e) => Err(e),
            };
        }
        let path = if self.cloudy() {
            "search/jql"
        } else {
            "search"
        };
        let body = json!({ "jql": jql(q)?, "maxResults": ROWS, "fields": ROW_FIELDS });
        let v = self.ask(path, Some(body))?;
        let found = v["issues"].as_array().ok_or(Fail::NotIt)?;
        let rows: Vec<Row> = found.iter().filter_map(|i| self.row(i)).collect();
        if rows.is_empty() {
            if let Err(e @ (Fail::Token | Fail::Captcha)) = self.me() {
                return Err(e);
            }
        }
        Ok(rows)
    }

    fn task(&self, key: &str) -> Result<Task, Fail> {
        let key = checked_key(key)?;
        let fields = "summary,status,assignee,labels,updated,description,reporter,comment";
        let v = self
            .ask(&format!("issue/{key}?fields={fields}"), None)
            .map_err(|e| match e {
                Fail::NotFound => self.doubted(e),
                e => e,
            })?;
        let f = &v["fields"];
        let all = f["comment"]["comments"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Ok(Task {
            row: self.row(&v).ok_or(Fail::NotIt)?,
            body: self.markdown(&f["description"]),
            author: name(&f["reporter"], "displayName"),
            comments: all[all.len().saturating_sub(COMMENTS_MAX)..]
                .iter()
                .map(|c| Comment {
                    author: name(&c["author"], "displayName"),
                    body: self.markdown(&c["body"]),
                    at: c["created"].as_str().and_then(when),
                })
                .collect(),
        })
    }

    fn moves(&self, key: &str) -> Result<Vec<Move>, Fail> {
        let v = self
            .ask(&format!("issue/{}/transitions", checked_key(key)?), None)
            .map_err(|e| match e {
                Fail::NotFound => self.doubted(e),
                e => e,
            })?;
        let all = v["transitions"].as_array().ok_or(Fail::NotIt)?;
        Ok(all
            .iter()
            .filter_map(|t| {
                Some(Move {
                    id: t["id"].as_str()?.to_string(),
                    // The status it leads to, as the row says it; a transition's own name is
                    // often a verb ("Close issue").
                    name: match name(&t["to"], "name") {
                        n if n.is_empty() => name(t, "name"),
                        n => n,
                    },
                    stage: stage(&t["to"]),
                })
            })
            .collect())
    }

    fn set_status(&self, key: &str, to: &Move) -> Result<(), Fail> {
        let path = format!("issue/{}/transitions", checked_key(key)?);
        match self.send(&path, Some(json!({ "transition": { "id": to.id } }))) {
            Ok(_) => Ok(()),
            // A transition's screen may want more than a click (a resolution, a comment).
            Err(Fail::Said(s)) => Err(Fail::Said(format!("{s} Change it on Jira\u{2019}s page."))),
            Err(e) => Err(e),
        }
    }
}

impl Service for Jira {
    fn me(&self) -> Result<String, Fail> {
        let v = self.ask("myself", None).map_err(|e| match e {
            // Every Jira has /myself: without it the address is wrong.
            Fail::NotFound => Fail::NotIt,
            e => e,
        })?;
        match name(&v, "displayName") {
            n if n.is_empty() => Err(Fail::NotIt),
            n => Ok(n),
        }
    }

    fn scopes(&self) -> Result<Vec<TaskScope>, Fail> {
        let mut found: Vec<Value> = vec![];
        if self.cloudy() {
            // 500 projects are enough to choose from.
            for page in 0..10 {
                let at = page * 50;
                let mut v = self.ask(
                    &format!("project/search?orderBy=name&maxResults=50&startAt={at}"),
                    None,
                )?;
                match v["values"].take() {
                    Value::Array(a) => found.extend(a),
                    _ => return Err(Fail::NotIt),
                }
                if v["isLast"] != false {
                    break;
                }
            }
        } else {
            match self.ask("project", None)? {
                Value::Array(a) => found = a,
                _ => return Err(Fail::NotIt),
            }
        }
        let mut out: Vec<TaskScope> = found
            .iter()
            .filter_map(|p| {
                let key = p["key"].as_str()?;
                Some(TaskScope {
                    source: self.source,
                    id: key.to_string(),
                    name: line(&format!("{} ({key})", name(p, "name")), 100),
                })
            })
            .collect();
        if out.is_empty() {
            if let Err(e @ (Fail::Token | Fail::Captcha)) = self.me() {
                return Err(e);
            }
        }
        out.sort_by_key(|s| s.name.to_lowercase());
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::fake::Fake;

    fn cloud(f: &Fake) -> Jira {
        let t = Secret::parse("tok").unwrap();
        Jira::cloud("https://acme.atlassian.net", "m@acme.test", &t, f.http())
    }

    fn server(f: &Fake) -> Jira {
        let t = Secret::parse("pat").unwrap();
        Jira::server("https://jira.acme.test/jira", &t, f.http())
    }

    const ME: &str = r#"{"accountId":"5b10a","displayName":"Mia Krystof","active":true}"#;
    const NOBODY: &str = "Client must be authenticated to access this resource.";

    fn issue(description: &str) -> String {
        format!(
            r#"{{"id":"10001","key":"WG-7","fields":{{"summary":"Fix login","labels":["bug"],"updated":"2026-01-02T03:04:05.000+0000",
            "status":{{"id":"3","name":"In Progress","statusCategory":{{"id":4,"key":"indeterminate","name":"In Progress"}}}},
            "assignee":{{"displayName":"Mia Krystof"}},"reporter":{{"displayName":"Ann"}},"description":{description},
            "comment":{{"comments":[{{"author":{{"displayName":"Bob"}},"body":{description},"created":"2026-01-02T03:04:05.000+0000"}}]}}}}}}"#
        )
    }

    const ADF: &str = r#"{"type":"doc","version":1,"content":[{"type":"paragraph","content":[{"type":"text","text":"Steps","marks":[{"type":"strong"}]}]}]}"#;

    #[test]
    fn cloud_lists_through_the_new_search() {
        let f = Fake::new(&[(
            200,
            &format!(r#"{{"isLast":true,"issues":[{}]}}"#, issue("null")),
        )]);
        let q = Query {
            text: "log\"in OR (x) \\".into(),
            mine: true,
            scope: Some("WG".into()),
            ..Query::default()
        };
        let rows = cloud(&f).list(&q).unwrap();
        assert_eq!(rows[0].key, "WG-7");
        assert_eq!(rows[0].status.stage, Stage::Doing);
        assert_eq!(rows[0].url, "https://acme.atlassian.net/browse/WG-7");
        assert_eq!(rows[0].updated, Some(1_767_323_045_000));
        let (url, auth, _) = f.asked(0);
        assert_eq!(url, "https://acme.atlassian.net/rest/api/3/search/jql");
        assert_eq!(auth, "Basic bUBhY21lLnRlc3Q6dG9r");
        assert_eq!(
            f.body(0)["jql"],
            "statusCategory != Done AND assignee = currentUser() AND project = \"WG\" AND text ~ \"log in or x*\" ORDER BY updated DESC"
        );
    }

    #[test]
    fn self_hosted_uses_v2_and_a_bearer_token() {
        let f = Fake::new(&[
            (
                200,
                &format!(
                    r#"{{"startAt":0,"maxResults":50,"total":1,"issues":[{}]}}"#,
                    issue("null")
                ),
            ),
            (200, &issue(r#""h2. Steps\n# go""#)),
        ]);
        let j = server(&f);
        assert_eq!(
            j.list(&Query::default()).unwrap()[0].url,
            "https://jira.acme.test/jira/browse/WG-7"
        );
        let (url, auth, _) = f.asked(0);
        assert_eq!(url, "https://jira.acme.test/jira/rest/api/2/search");
        assert_eq!(auth, "Bearer pat");
        let t = j.task("wg-7").unwrap();
        assert_eq!(t.body, "## Steps\n1. go");
        assert!(f.asked(1).0.contains("/rest/api/2/issue/WG-7?fields="));
        assert_eq!(f.asked(1).2, "");
    }

    #[test]
    fn a_cloud_issue_reads_as_markdown() {
        let f = Fake::new(&[(200, &issue(ADF))]);
        let t = cloud(&f).task("WG-7").unwrap();
        assert_eq!((t.body.as_str(), t.author.as_str()), ("**Steps**", "Ann"));
        assert_eq!(
            t.comments[0],
            Comment {
                author: "Bob".into(),
                body: "**Steps**".into(),
                at: Some(1_767_323_045_000)
            }
        );
    }

    #[test]
    fn a_key_in_the_search_opens_that_issue() {
        let q = |text: &str, filter| Query {
            text: text.into(),
            filter,
            ..Query::default()
        };
        let f = Fake::new(&[
            (200, &issue("null")),
            (200, &issue("null")),
            (
                404,
                r#"{"errorMessages":["Issue does not exist"],"errors":{}}"#,
            ),
            (200, ME),
        ]);
        let j = cloud(&f);
        assert_eq!(j.list(&q("wg-7", Filter::Open)).unwrap().len(), 1);
        assert_eq!(j.list(&q("wg-7", Filter::Done)).unwrap().len(), 0);
        assert_eq!(j.list(&q("WG-9", Filter::Open)).unwrap().len(), 0);
    }

    #[test]
    fn an_expired_token_never_looks_like_no_issues() {
        // Jira may treat a bad token as nobody: 200 with nothing in it, or 404.
        let f = Fake::new(&[(200, r#"{"issues":[],"isLast":true}"#), (401, NOBODY)]);
        assert_eq!(cloud(&f).list(&Query::default()).unwrap_err(), Fail::Token);
        let f = Fake::new(&[(404, "{}"), (401, NOBODY)]);
        assert_eq!(server(&f).task("WG-1").unwrap_err(), Fail::Token);
        let f = Fake::new(&[(200, "[]"), (401, NOBODY)]);
        assert_eq!(server(&f).scopes().unwrap_err(), Fail::Token);
        // Really empty, really not there.
        let f = Fake::new(&[(200, r#"{"issues":[]}"#), (200, ME)]);
        assert_eq!(cloud(&f).list(&Query::default()), Ok(vec![]));
        let f = Fake::new(&[(404, "{}"), (200, ME)]);
        assert_eq!(cloud(&f).task("WG-1").unwrap_err(), Fail::NotFound);
    }

    #[test]
    fn failures_are_told_apart() {
        let me = |r: Response| server(&Fake::one(Ok(r))).me().unwrap_err();
        let r = |status, body: &str| Response {
            status,
            body: body.into(),
            ..Response::default()
        };
        assert_eq!(me(r(401, NOBODY)), Fail::Token);
        assert_eq!(me(r(403, "{}")), Fail::Permission);
        assert_eq!(
            me(Response {
                captcha: true,
                ..r(403, "")
            }),
            Fail::Captcha
        );
        assert_eq!(
            me(Response {
                retry_after: Some(5),
                ..r(429, "")
            }),
            Fail::Busy(Some(5))
        );
        assert_eq!(
            me(Response {
                location: Some("https://sso.acme.test/login?x".into()),
                ..r(302, "")
            }),
            Fail::Moved("sso.acme.test".into())
        );
        assert_eq!(me(r(503, "")), Fail::Server(503));
        assert_eq!(me(r(404, "")), Fail::NotIt);
        assert_eq!(me(r(200, "<html>")), Fail::NotIt);
    }

    #[test]
    fn a_status_change_is_a_transition() {
        let f = Fake::new(&[
            (
                200,
                r#"{"transitions":[{"id":"2","name":"Close Issue","to":{"id":"10000","name":"Done","statusCategory":{"key":"done"}}},{"id":"5","name":"Start"}]}"#,
            ),
            (204, ""),
            (
                400,
                r#"{"errorMessages":[],"errors":{"resolution":"Resolution is required."}}"#,
            ),
        ]);
        let j = cloud(&f);
        let m = j.moves("WG-7").unwrap();
        assert_eq!((m[0].name.as_str(), m[0].stage), ("Done", Stage::Done));
        assert_eq!(m[1].name, "Start");
        j.set_status("WG-7", &m[0]).unwrap();
        assert_eq!(f.body(1), json!({ "transition": { "id": "2" } }));
        let e = j.set_status("WG-7", &m[0]).unwrap_err();
        assert!(matches!(&e, Fail::Said(s) if s.starts_with("Resolution is required.")));
    }

    #[test]
    fn projects_from_both_kinds() {
        let f = Fake::new(&[
            (
                200,
                r#"{"isLast":false,"values":[{"key":"WG","name":"Wraith"}]}"#,
            ),
            (
                200,
                r#"{"isLast":true,"values":[{"key":"AB","name":"Alpha"}]}"#,
            ),
        ]);
        let names: Vec<_> = cloud(&f)
            .scopes()
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["Alpha (AB)", "Wraith (WG)"]);
        assert!(f.asked(1).0.ends_with("startAt=50"));
        let f = Fake::new(&[(200, r#"[{"id":"1","key":"WG","name":"Wraith"}]"#)]);
        assert_eq!(server(&f).scopes().unwrap()[0].id, "WG");
        assert!(jql(&Query {
            scope: Some("W\" OR 1".into()),
            ..Query::default()
        })
        .is_err());
    }
}

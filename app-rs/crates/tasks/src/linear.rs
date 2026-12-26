//! Linear's GraphQL API with a personal API key (https://linear.app/developers/graphql). A key
//! goes into `Authorization` as it is, without `Bearer`. What the user typed is always a
//! variable, never part of the query's text.

use serde_json::{json, Value};
use wraithgrid_core::task_link::{TaskScope, TaskSource};
use wraithgrid_i18n::t;
use wraithgrid_secrets::Secret;

use crate::http::{common, Fail, Http, Request, Response};
use crate::{
    checked_key, issue_key, line, text, title, when, Comment, Filter, Move, Query, Row, Service,
    Stage, Status, Task, Tracker, BODY_MAX, COMMENTS_MAX, NAME_MAX, ROWS,
};

const API: &str = "https://api.linear.app/graphql";
const SITE: &str = "https://linear.app/";

const ME: &str = "query { viewer { name email organization { name } } }";
const WORKSPACE: &str = "query { organization { urlKey } }";
const TEAMS: &str =
    "query($after: String) { teams(first: 100, after: $after) { nodes { id key name } pageInfo { hasNextPage endCursor } } }";
const LIST: &str = "query($filter: IssueFilter, $first: Int) { issues(filter: $filter, first: $first, orderBy: updatedAt) { nodes { identifier title url updatedAt state { name type } assignee { displayName } labels(first: 10) { nodes { name } } } } }";
const ISSUE: &str = "query($id: String!) { issue(id: $id) { identifier title url updatedAt description state { name type } assignee { displayName } creator { displayName } labels(first: 20) { nodes { name } } comments(first: 100) { nodes { body createdAt user { displayName } botActor { name } } } } }";
const STATES: &str = "query($id: String!) { issue(id: $id) { state { id } team { states(first: 100) { nodes { id name type position } } } } }";
const UPDATE: &str = "mutation($id: String!, $state: String!) { issueUpdate(id: $id, input: { stateId: $state }) { success } }";

pub struct Linear {
    key: Secret,
    http: Http,
}

impl Linear {
    pub fn new(key: Secret, http: Http) -> Linear {
        Linear { key, http }
    }

    fn ask(&self, query: &str, variables: Value) -> Result<Value, Fail> {
        let r = (self.http)(&Request {
            url: API,
            auth: self.key.expose(),
            body: Some(json!({ "query": query, "variables": variables }).to_string()),
        })
        .map_err(Fail::Network)?;
        answer(&r)
    }
}

/// `data`, or what `errors` says: Linear answers some failures with status 200 or 400.
fn answer(r: &Response) -> Result<Value, Fail> {
    let v: Value = serde_json::from_str(&r.body).unwrap_or(Value::Null);
    let first = &v["errors"][0];
    if first.is_object() {
        let ext = &first["extensions"];
        let said = |k: &Value| line(k.as_str().unwrap_or(""), 300);
        let message = said(&first["message"]);
        return Err(match ext["code"].as_str().unwrap_or("") {
            "AUTHENTICATION_ERROR" => Fail::Token,
            "FORBIDDEN" => Fail::Permission,
            "RATELIMITED" => Fail::Busy(r.retry_after),
            _ if r.status == 401 => Fail::Token,
            _ if r.status == 403 => Fail::Permission,
            _ if message.starts_with("Entity not found") => Fail::NotFound,
            _ => {
                let shown = said(&ext["userPresentableMessage"]);
                Fail::Said(match (shown.is_empty(), message.is_empty()) {
                    (false, _) => shown,
                    (_, false) => message,
                    _ => t!("the request failed.").into(),
                })
            }
        });
    }
    if let Some(f) = common(r) {
        return Err(f);
    }
    match v.get("data") {
        Some(d) if r.status == 200 && d.is_object() => Ok(d.clone()),
        _ => Err(Fail::NotIt),
    }
}

/// `https://linear.app/acme`, from a workspace's key in its addresses.
fn workspace(key: &str) -> Option<String> {
    let ok = !key.is_empty()
        && key.len() <= 100
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    ok.then(|| format!("{SITE}{key}"))
}

/// The workspace's address as `integrations.json` has it, checked again.
pub(crate) fn workspace_base(saved: &str) -> Option<String> {
    workspace(saved.strip_prefix(SITE)?)
}

fn stage(kind: &str) -> Stage {
    match kind {
        "started" => Stage::Doing,
        "completed" | "canceled" | "duplicate" => Stage::Done,
        // triage, backlog, unstarted
        _ => Stage::Todo,
    }
}

fn nodes(v: &Value) -> &[Value] {
    v["nodes"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn name(v: &Value, key: &str) -> String {
    line(v[key].as_str().unwrap_or(""), NAME_MAX)
}

fn row(v: &Value) -> Option<Row> {
    let url = v["url"].as_str().unwrap_or("");
    Some(Row {
        source: TaskSource::Linear,
        key: issue_key(v["identifier"].as_str()?)?,
        title: title(v["title"].as_str().unwrap_or("")),
        status: Status {
            name: name(&v["state"], "name"),
            stage: stage(v["state"]["type"].as_str().unwrap_or("")),
        },
        who: name(&v["assignee"], "displayName"),
        labels: nodes(&v["labels"])
            .iter()
            .map(|l| name(l, "name"))
            .collect(),
        updated: v["updatedAt"].as_str().and_then(when),
        url: if url.starts_with(SITE) && !url.contains(char::is_whitespace) {
            url.to_string()
        } else {
            String::new()
        },
    })
}

/// Every word of the search in the title or description, or the whole of it an issue's key.
fn filter(q: &Query) -> Value {
    let done = json!(["completed", "canceled", "duplicate"]);
    let mut all = vec![json!({ "state": { "type": match q.filter {
        Filter::Open => json!({ "nin": done }),
        Filter::Doing => json!({ "eq": "started" }),
        Filter::Done => json!({ "in": done }),
    } } })];
    if q.mine {
        all.push(json!({ "assignee": { "isMe": { "eq": true } } }));
    }
    if let Some(team) = &q.scope {
        all.push(json!({ "team": { "id": { "eq": team } } }));
    }
    match issue_key(&q.text) {
        Some(key) => {
            let (team, n) = key.rsplit_once('-').unwrap_or_default();
            all.push(json!({ "number": { "eq": n.parse::<u32>().unwrap_or(0) } }));
            all.push(json!({ "team": { "key": { "eq": team } } }));
        }
        None => all.extend(q.text.split_whitespace().take(8).map(|w| {
            json!({ "or": [
                { "title": { "containsIgnoreCase": w } },
                { "description": { "containsIgnoreCase": w } },
            ] })
        })),
    }
    json!({ "and": all })
}

impl Tracker for Linear {
    fn list(&self, q: &Query) -> Result<Vec<Row>, Fail> {
        let v = self.ask(LIST, json!({ "filter": filter(q), "first": ROWS }))?;
        Ok(nodes(&v["issues"]).iter().filter_map(row).collect())
    }

    fn task(&self, key: &str) -> Result<Task, Fail> {
        let v = self.ask(ISSUE, json!({ "id": checked_key(key)? }))?;
        let v = &v["issue"];
        let mut comments: Vec<Comment> = nodes(&v["comments"])
            .iter()
            .take(COMMENTS_MAX)
            .map(|c| Comment {
                author: match name(&c["user"], "displayName") {
                    n if n.is_empty() => name(&c["botActor"], "name"),
                    n => n,
                },
                body: text(c["body"].as_str().unwrap_or(""), BODY_MAX),
                at: c["createdAt"].as_str().and_then(when),
            })
            .collect();
        comments.sort_by_key(|c| c.at);
        Ok(Task {
            row: row(v).ok_or(Fail::NotFound)?,
            body: text(v["description"].as_str().unwrap_or(""), BODY_MAX),
            author: name(&v["creator"], "displayName"),
            comments,
        })
    }

    fn moves(&self, key: &str) -> Result<Vec<Move>, Fail> {
        let v = self.ask(STATES, json!({ "id": checked_key(key)? }))?;
        let now = v["issue"]["state"]["id"].as_str().unwrap_or("");
        let mut found: Vec<&Value> = nodes(&v["issue"]["team"]["states"]).iter().collect();
        // As a Linear board has them: by kind, then by its order.
        let order = |v: &Value| match v["type"].as_str().unwrap_or("") {
            "triage" => 0,
            "backlog" => 1,
            "unstarted" => 2,
            "started" => 3,
            "completed" => 4,
            _ => 5,
        };
        found.sort_by(|a, b| {
            let at = |v: &Value| v["position"].as_f64().unwrap_or(0.);
            order(a).cmp(&order(b)).then(at(a).total_cmp(&at(b)))
        });
        Ok(found
            .into_iter()
            .filter_map(|s| {
                let id = s["id"].as_str().filter(|id| *id != now)?;
                Some(Move {
                    id: id.to_string(),
                    name: name(s, "name"),
                    stage: stage(s["type"].as_str().unwrap_or("")),
                })
            })
            .collect())
    }

    fn set_status(&self, key: &str, to: &Move) -> Result<(), Fail> {
        let v = self.ask(UPDATE, json!({ "id": checked_key(key)?, "state": to.id }))?;
        match v["issueUpdate"]["success"].as_bool() {
            Some(true) => Ok(()),
            _ => Err(Fail::Said(t!("the status wasn’t changed.").into())),
        }
    }
}

impl Service for Linear {
    fn me(&self) -> Result<String, Fail> {
        let v = self.ask(ME, json!({}))?;
        let who = name(&v["viewer"], "name");
        let org = name(&v["viewer"]["organization"], "name");
        match (who.is_empty(), org.is_empty()) {
            (true, _) => Err(Fail::NotIt),
            (_, true) => Ok(who),
            _ => Ok(format!("{who} ({org})")),
        }
    }

    fn site(&self) -> Result<Option<String>, Fail> {
        let v = self.ask(WORKSPACE, json!({}))?;
        workspace(v["organization"]["urlKey"].as_str().unwrap_or(""))
            .map(Some)
            .ok_or(Fail::NotIt)
    }

    fn scopes(&self) -> Result<Vec<TaskScope>, Fail> {
        let mut out: Vec<TaskScope> = vec![];
        let mut after = Value::Null;
        // 500 teams are enough to choose from.
        for _ in 0..5 {
            let v = self.ask(TEAMS, json!({ "after": after }))?;
            out.extend(nodes(&v["teams"]).iter().filter_map(|t| {
                Some(TaskScope {
                    source: TaskSource::Linear,
                    id: t["id"].as_str()?.to_string(),
                    name: line(t["name"].as_str()?, 100),
                })
            }));
            let page = &v["teams"]["pageInfo"];
            if page["hasNextPage"] != true {
                break;
            }
            after = page["endCursor"].clone();
        }
        out.sort_by_key(|s| s.name.to_lowercase());
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::fake::Fake;
    use crate::http::NoAnswer;

    fn linear(f: &Fake) -> Linear {
        Linear::new(Secret::parse("lin_api_x").unwrap(), f.http())
    }

    /// Left open: a test adds fields or the last brace.
    const ISSUE_JSON: &str = r#"{"identifier":"ENG-12","title":"Fix\nlogin","url":"https://linear.app/acme/issue/ENG-12/fix","updatedAt":"2026-01-02T03:04:05.000Z","state":{"name":"In Progress","type":"started"},"assignee":{"displayName":"mia"},"labels":{"nodes":[{"name":"Bug"}]}"#;

    #[test]
    fn lists_with_the_key_as_it_is_and_the_search_as_a_variable() {
        let f = Fake::new(&[(
            200,
            &format!(
                r#"{{"data":{{"issues":{{"nodes":[{ISSUE_JSON}}},{{"title":"no key"}}]}}}}}}"#
            ),
        )]);
        let q = Query {
            text: "log\" }in  out".into(),
            filter: Filter::Open,
            mine: true,
            scope: Some("team-1".into()),
        };
        let rows = linear(&f).list(&q).unwrap();
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!((r.key.as_str(), r.title.as_str()), ("ENG-12", "Fix login"));
        assert_eq!((r.who.as_str(), r.status.stage), ("mia", Stage::Doing));
        assert_eq!(
            (r.labels[0].as_str(), r.updated),
            ("Bug", Some(1_767_323_045_000))
        );

        let (url, auth, _) = f.asked(0);
        assert_eq!((url.as_str(), auth.as_str()), (API, "lin_api_x"));
        let body = f.body(0);
        assert_eq!(body["query"], LIST);
        assert_eq!(
            body["variables"]["filter"]["and"],
            json!([
                { "state": { "type": { "nin": ["completed", "canceled", "duplicate"] } } },
                { "assignee": { "isMe": { "eq": true } } },
                { "team": { "id": { "eq": "team-1" } } },
                { "or": [{ "title": { "containsIgnoreCase": "log\"" } }, { "description": { "containsIgnoreCase": "log\"" } }] },
                { "or": [{ "title": { "containsIgnoreCase": "}in" } }, { "description": { "containsIgnoreCase": "}in" } }] },
                { "or": [{ "title": { "containsIgnoreCase": "out" } }, { "description": { "containsIgnoreCase": "out" } }] },
            ])
        );
        let by_key = filter(&Query {
            text: "eng-7".into(),
            ..Query::default()
        });
        assert_eq!(by_key["and"][1], json!({ "number": { "eq": 7 } }));
        assert_eq!(
            by_key["and"][2],
            json!({ "team": { "key": { "eq": "ENG" } } })
        );
    }

    #[test]
    fn opens_an_issue_with_its_comments_oldest_first() {
        let f = Fake::new(&[(
            200,
            &format!(
                r#"{{"data":{{"issue":{ISSUE_JSON},"description":"Steps\n1. go","creator":{{"displayName":"ann"}},"comments":{{"nodes":[
                {{"body":"later","createdAt":"2026-01-03T00:00:00Z","user":null,"botActor":{{"name":"GitHub"}}}},
                {{"body":"first","createdAt":"2026-01-02T00:00:00Z","user":{{"displayName":"mia"}}}}]}}}}}}}}"#
            ),
        )]);
        let t = linear(&f).task("eng-12").unwrap();
        assert_eq!(
            (t.body.as_str(), t.author.as_str()),
            ("Steps\n1. go", "ann")
        );
        let who: Vec<_> = t.comments.iter().map(|c| c.author.as_str()).collect();
        assert_eq!(who, ["mia", "GitHub"]);
        assert_eq!(f.body(0)["variables"]["id"], "ENG-12");
        // A key that isn't one never leaves.
        assert_eq!(linear(&f).task("x/../y").unwrap_err(), Fail::NotFound);
    }

    #[test]
    fn status_choices_and_a_change() {
        let f = Fake::new(&[
            (
                200,
                r#"{"data":{"issue":{"state":{"id":"s2"},"team":{"states":{"nodes":[
                {"id":"s4","name":"Done","type":"completed","position":1},
                {"id":"s2","name":"Todo","type":"unstarted","position":2},
                {"id":"s3b","name":"In Review","type":"started","position":9},
                {"id":"s3","name":"In Progress","type":"started","position":3}]}}}}}"#,
            ),
            (200, r#"{"data":{"issueUpdate":{"success":true}}}"#),
            (200, r#"{"data":{"issueUpdate":{"success":false}}}"#),
        ]);
        let l = linear(&f);
        let m = l.moves("ENG-12").unwrap();
        let names: Vec<_> = m.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["In Progress", "In Review", "Done"]);
        l.set_status("ENG-12", &m[0]).unwrap();
        assert_eq!(
            f.body(1)["variables"],
            json!({ "id": "ENG-12", "state": "s3" })
        );
        assert!(l.set_status("ENG-12", &m[0]).is_err());
    }

    #[test]
    fn failures_are_told_apart() {
        // The first is what api.linear.app really answers to a wrong key (2026-12-24).
        let wrong_key = r#"{"errors":[{"message":"Authentication required, not authenticated","extensions":{"type":"authentication error","code":"AUTHENTICATION_ERROR","statusCode":401,"userError":true,"userPresentableMessage":"You need to authenticate to access this operation.","meta":{},"http":{"status":401}}}]}"#;
        let err = |status, code: &str, m: &str| {
            let b = format!(
                r#"{{"errors":[{{"message":"{m}","extensions":{{"code":"{code}"}}}}],"data":null}}"#
            );
            linear(&Fake::new(&[(status, &b)])).me().unwrap_err()
        };
        assert_eq!(
            linear(&Fake::new(&[(401, wrong_key)])).me().unwrap_err(),
            Fail::Token
        );
        assert_eq!(err(200, "FORBIDDEN", "no"), Fail::Permission);
        assert_eq!(err(400, "RATELIMITED", "slow down"), Fail::Busy(None));
        assert_eq!(
            err(200, "INPUT_ERROR", "Entity not found: Issue"),
            Fail::NotFound
        );
        assert_eq!(err(400, "", "Odd"), Fail::Said("Odd".into()));
        let plain = |status, b| linear(&Fake::new(&[(status, b)])).me().unwrap_err();
        assert_eq!(plain(502, "<html>"), Fail::Server(502));
        assert_eq!(plain(200, "<html>"), Fail::NotIt);
        let down = Fake::one(Err(NoAnswer::Unreachable));
        assert_eq!(
            linear(&down).me().unwrap_err(),
            Fail::Network(NoAnswer::Unreachable)
        );
    }

    #[test]
    fn who_and_the_teams_over_two_pages() {
        let f = Fake::new(&[
            (
                200,
                r#"{"data":{"viewer":{"name":"Mia","email":"m@x","organization":{"name":"Acme"}}}}"#,
            ),
            (
                200,
                r#"{"data":{"teams":{"nodes":[{"id":"t1","key":"ENG","name":"Engineering"}],"pageInfo":{"hasNextPage":true,"endCursor":"c1"}}}}"#,
            ),
            (
                200,
                r#"{"data":{"teams":{"nodes":[{"id":"t2","key":"DES","name":"Design"}],"pageInfo":{"hasNextPage":false}}}}"#,
            ),
        ]);
        let l = linear(&f);
        assert_eq!(l.me().unwrap(), "Mia (Acme)");
        let names: Vec<_> = l.scopes().unwrap().into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Design", "Engineering"]);
        assert_eq!(f.body(2)["variables"]["after"], "c1");
    }
}

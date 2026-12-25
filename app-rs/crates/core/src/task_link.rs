//! A chat's linked issue and a project's Linear team or Jira project (#276), as config.json
//! keeps them. Small on purpose: what a chat needs to show the issue without asking its tracker.
//! No token is ever here (crates/secrets has those).

use serde::Serialize;
use serde_json::Value;

/// Where an issue lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskSource {
    Github,
    Linear,
    JiraCloud,
    JiraServer,
}

impl TaskSource {
    pub const ALL: [TaskSource; 4] = [
        TaskSource::Github,
        TaskSource::Linear,
        TaskSource::JiraCloud,
        TaskSource::JiraServer,
    ];

    /// As saved, and the name its token is kept under.
    pub fn as_str(self) -> &'static str {
        match self {
            TaskSource::Github => "github",
            TaskSource::Linear => "linear",
            TaskSource::JiraCloud => "jira-cloud",
            TaskSource::JiraServer => "jira-server",
        }
    }

    pub fn parse(s: &str) -> Option<TaskSource> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            TaskSource::Github => "GitHub",
            TaskSource::Linear => "Linear",
            TaskSource::JiraCloud => "Jira Cloud",
            TaskSource::JiraServer => "Jira (self-hosted)",
        }
    }
}

/// The issue a chat was started from. It stays with the chat across an account switch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TaskLink {
    pub source: TaskSource,
    /// `ENG-12`, or `#12` on GitHub.
    pub key: String,
    pub title: String,
    pub url: String,
}

/// The Linear team or Jira project a project's Tasks list is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TaskScope {
    pub source: TaskSource,
    /// Linear's team id, Jira's project key.
    pub id: String,
    pub name: String,
}

pub const TASK_KEY_MAX: usize = 64;
pub const TASK_TITLE_MAX: usize = 300;
const URL_MAX: usize = 2048;

/// A short text on one line, not empty.
fn line(v: Option<&Value>, max: usize) -> Option<String> {
    v?.as_str()
        .filter(|s| !s.is_empty() && s.chars().count() <= max && !s.chars().any(char::is_control))
        .map(String::from)
}

fn source(v: &Value) -> Option<TaskSource> {
    TaskSource::parse(v.get("source")?.as_str()?)
}

/// None for anything odd: the chat then simply has no linked issue.
pub fn parse_task_link(v: &Value) -> Option<TaskLink> {
    let url = line(v.get("url"), URL_MAX)?;
    // It is opened in the browser on a click; http is a self-hosted Jira on this computer.
    let web = url.starts_with("https://") || url.starts_with("http://");
    if !web || url.contains(char::is_whitespace) {
        return None;
    }
    Some(TaskLink {
        source: source(v)?,
        key: line(v.get("key"), TASK_KEY_MAX)?,
        title: line(v.get("title"), TASK_TITLE_MAX)?,
        url,
    })
}

/// At most one scope per tracker; odd entries drop alone.
pub fn parse_task_scopes(v: &Value) -> Option<Vec<TaskScope>> {
    let mut out: Vec<TaskScope> = vec![];
    for s in v.as_array()?.iter().take(16) {
        let scope = || {
            Some(TaskScope {
                source: source(s)?,
                id: line(s.get("id"), 128)?,
                name: line(s.get("name"), 128)?,
            })
        };
        if let Some(scope) = scope().filter(|s| out.iter().all(|o| o.source != s.source)) {
            out.push(scope);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_link_round_trips_and_odd_ones_are_none() {
        let v = json!({ "source": "jira-server", "key": "ABC-1", "title": "Fix it", "url": "http://127.0.0.1:8080/browse/ABC-1" });
        let link = parse_task_link(&v).unwrap();
        assert_eq!(serde_json::to_value(&link).unwrap(), v);
        for (k, bad) in [
            ("source", json!("trello")),
            ("key", json!("")),
            ("title", json!("a\nb")),
            ("url", json!("javascript:alert(1)")),
            ("url", json!("https://x y")),
            ("url", json!(null)),
        ] {
            let mut v = v.clone();
            v[k] = bad;
            assert_eq!(parse_task_link(&v), None, "{v}");
        }
    }

    #[test]
    fn scopes_keep_one_per_tracker() {
        let v = json!([
            { "source": "linear", "id": "t1", "name": "Engineering" },
            { "source": "linear", "id": "t2", "name": "Design" },
            { "source": "jira-cloud", "id": "", "name": "x" },
            { "source": "jira-cloud", "id": "WG", "name": "Wraithgrid" },
        ]);
        let ids: Vec<String> = parse_task_scopes(&v)
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(ids, ["t1", "WG"]);
        assert_eq!(parse_task_scopes(&json!({})), None);
    }
}

//! A plugin's side panel: a list of plain parts the plugin sends whole and the app draws. It
//! has no colours, sizes, pictures or places on the screen, so it can't look like a dialog of
//! ours or cover one.

use serde::Deserialize;
use serde_json::Value;

use crate::text::{line, lines};

pub const NODES_MAX: usize = 500;
const ACTIONS_MAX: usize = 3;
const OPTIONS_MAX: usize = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    None,
    Ok,
    Warn,
    Error,
    Busy,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub id: String,
    pub label: String,
    /// One of the app's icons; without one the label is shown.
    pub icon: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Section {
        title: String,
    },
    Row {
        id: String,
        label: String,
        detail: String,
        icon: String,
        state: State,
        actions: Vec<Action>,
    },
    Text {
        text: String,
    },
    Button {
        id: String,
        label: String,
    },
    Input {
        id: String,
        label: String,
        value: String,
        placeholder: String,
    },
    Toggle {
        id: String,
        label: String,
        on: bool,
    },
    Select {
        id: String,
        label: String,
        value: String,
        options: Vec<(String, String)>,
    },
    /// 0 to 1.
    Progress {
        label: String,
        value: f32,
    },
    Divider,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Raw {
    kind: String,
    id: String,
    title: String,
    label: String,
    detail: String,
    text: String,
    icon: String,
    placeholder: String,
    state: State,
    value: Value,
    actions: Vec<RawAction>,
    options: Vec<RawOption>,
}

#[derive(Deserialize)]
struct RawAction {
    id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    icon: String,
}

#[derive(Deserialize)]
struct RawOption {
    value: String,
    label: String,
}

/// A name the plugin gives a part, sent back when it is used.
fn id(s: &str) -> Result<String, String> {
    if s.is_empty() || s.len() > 200 || s.chars().any(char::is_control) {
        return Err("a part that can be used needs an id, 200 characters at most".into());
    }
    Ok(s.to_string())
}

/// The parts of a `panel.set`, or why they can't be drawn.
pub fn parse(body: &Value) -> Result<Vec<Node>, String> {
    let all = body.as_array().ok_or("body must be a list")?;
    if all.len() > NODES_MAX {
        return Err(format!("a panel has {NODES_MAX} parts at most"));
    }
    all.iter().map(node).collect()
}

fn node(v: &Value) -> Result<Node, String> {
    let r = Raw::deserialize(v).map_err(|e| e.to_string())?;
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        _ => String::new(),
    };
    Ok(match r.kind.as_str() {
        "section" => Node::Section {
            title: line(&r.title, 80),
        },
        "row" => {
            if r.actions.len() > ACTIONS_MAX {
                return Err(format!("a row has {ACTIONS_MAX} actions at most"));
            }
            Node::Row {
                // A row without an id is only read.
                id: if r.id.is_empty() {
                    String::new()
                } else {
                    id(&r.id)?
                },
                label: line(&r.label, 200),
                detail: line(&r.detail, 300),
                icon: line(&r.icon, 40),
                state: r.state,
                actions: r
                    .actions
                    .iter()
                    .map(|a| {
                        let label = line(&a.label, 40);
                        if label.is_empty() {
                            return Err("an action needs a label".to_string());
                        }
                        Ok(Action {
                            id: id(&a.id)?,
                            label,
                            icon: line(&a.icon, 40),
                        })
                    })
                    .collect::<Result<_, _>>()?,
            }
        }
        "text" => Node::Text {
            text: lines(&r.text, 4000),
        },
        "button" => Node::Button {
            id: id(&r.id)?,
            label: line(&r.label, 60),
        },
        "input" => Node::Input {
            id: id(&r.id)?,
            label: line(&r.label, 80),
            value: line(&text(&r.value), 2000),
            placeholder: line(&r.placeholder, 120),
        },
        "toggle" => Node::Toggle {
            id: id(&r.id)?,
            label: line(&r.label, 120),
            on: r.value.as_bool().unwrap_or(false),
        },
        "select" => {
            if r.options.is_empty() || r.options.len() > OPTIONS_MAX {
                return Err(format!("a select has 1 to {OPTIONS_MAX} options"));
            }
            Node::Select {
                id: id(&r.id)?,
                label: line(&r.label, 80),
                value: text(&r.value),
                options: (r.options.iter())
                    .map(|o| (o.value.chars().take(200).collect(), line(&o.label, 80)))
                    .collect(),
            }
        }
        "progress" => {
            let n = r.value.as_f64().filter(|n| n.is_finite()).unwrap_or(0.);
            Node::Progress {
                label: line(&r.label, 120),
                value: n.clamp(0., 1.) as f32,
            }
        }
        "divider" => Node::Divider,
        other => return Err(format!("there is no part “{}”", line(other, 40))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_panel_is_read_and_cleaned() {
        let p = parse(&json!([
            { "kind": "section", "title": "To\u{202e}day" },
            { "kind": "row", "label": "One\ntwo", "state": "ok", "actions": [{ "id": "x", "label": "Remove" }] },
            { "kind": "progress", "value": 7 },
            { "kind": "divider" }
        ]))
        .unwrap();
        assert_eq!(
            p[0],
            Node::Section {
                title: "Today".into()
            }
        );
        assert!(matches!(&p[1], Node::Row { label, state: State::Ok, .. } if label == "One two"));
        assert!(matches!(p[2], Node::Progress { value, .. } if value == 1.));
    }

    #[test]
    fn what_cant_be_drawn_is_refused_whole() {
        for bad in [
            json!({}),
            json!([{ "kind": "html", "text": "<b>" }]),
            json!([{ "kind": "button", "label": "No id" }]),
            json!([{ "kind": "select", "id": "s", "options": [] }]),
            json!([{ "kind": "row", "actions": [{"id":"1","label":"1"},{"id":"2","label":"2"},{"id":"3","label":"3"},{"id":"4","label":"4"}] }]),
            Value::Array(vec![json!({ "kind": "divider" }); NODES_MAX + 1]),
        ] {
            assert!(parse(&bad).is_err());
        }
    }
}

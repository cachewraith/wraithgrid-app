//! Tools Beekumi offers the agents it runs (#281): actions in the app itself, like using the
//! project's preview page. Two ways in, one call: `beekumi mcp`, an MCP server a CLI starts
//! for its own process (`register.rs`), and `beekumi <set> <action>` for the CLIs without one
//! (`client.rs`). Both pass the call through the background host as an `ask` named [`ASK_NAME`];
//! the window checks who asks (`access.rs`), then does it.
//!
//! A new kind of tool (#289, computer use) is a [`ToolSet`] here and a match arm in the window's
//! `shell/agent_tools.rs`; the way in, the checks and the MCP server stay as they are.

pub mod access;
pub mod client;
pub mod computer;
pub mod key;
pub mod mcp;
pub mod picture;
pub mod preview;
pub mod register;
pub mod team;

use serde_json::{json, Map, Value};

/// The `ask` a tool call goes to the window as.
pub const ASK_NAME: &str = "agentTool";
/// The pane a process runs in, and the secret that proves it (`key.rs`).
pub const PANE_VAR: &str = "BEEKUMI_PANE";
/// Set beside it: scripts written while the app was called Wraithgrid.
pub const OLD_PANE_VAR: &str = "WRAITHGRID_PANE";
pub const KEY_VAR: &str = "BEEKUMI_TOOL_KEY";
/// The set the MCP server asks for the names of the sets that are on for its pane.
pub const META_SET: &str = "tools";

/// One action an agent may ask for.
pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    /// Its arguments as a JSON Schema object.
    pub schema: fn() -> Value,
    /// Changes nothing: a CLI may allow it without asking.
    pub read_only: bool,
}

/// A group of tools the user turns on together.
pub struct ToolSet {
    /// In the tools' MCP names (`preview_click`) and on the command line (`beekumi preview`).
    pub id: &'static str,
    pub tools: &'static [Tool],
    /// The command line's words as (tool, arguments, file to write a picture to).
    pub parse_cli: fn(&[String]) -> Result<CliCall, String>,
    pub cli_help: &'static str,
}

/// What `beekumi <set> …` asks for.
#[derive(Debug, PartialEq)]
pub struct CliCall {
    pub tool: String,
    pub args: Value,
    pub out: Option<String>,
}

pub const SETS: &[&ToolSet] = &[&preview::SET, &computer::SET];

/// The set with this id.
pub fn set_of(id: &str) -> Option<&'static ToolSet> {
    SETS.iter().find(|s| s.id == id).copied()
}

/// A call as it reaches the window.
#[derive(Clone, PartialEq)]
pub struct ToolCall {
    pub pane: String,
    pub key: String,
    pub set: String,
    pub tool: String,
    pub args: Value,
}

impl ToolCall {
    pub fn body(&self) -> Value {
        json!({
            "pane": self.pane,
            "key": self.key,
            "set": self.set,
            "tool": self.tool,
            "args": self.args,
        })
    }

    pub fn parse(v: &Value) -> Option<ToolCall> {
        let s = |k: &str| v.get(k)?.as_str().map(String::from);
        Some(ToolCall {
            pane: s("pane")?,
            key: s("key")?,
            set: s("set")?,
            tool: s("tool")?,
            args: match v.get("args") {
                Some(a @ Value::Object(_)) => a.clone(),
                None | Some(Value::Null) => Value::Object(Map::new()),
                Some(_) => return None,
            },
        })
    }
}

/// A picture in an answer, base64.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub mime: String,
    pub data: String,
}

/// What a tool answers: words for the agent, or why it did not happen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolReply {
    pub text: String,
    pub picture: Option<Picture>,
    pub failed: bool,
}

impl ToolReply {
    pub fn ok(text: impl Into<String>) -> ToolReply {
        ToolReply {
            text: text.into(),
            ..Default::default()
        }
    }

    pub fn fail(text: impl Into<String>) -> ToolReply {
        ToolReply {
            text: text.into(),
            failed: true,
            ..Default::default()
        }
    }

    pub fn to_value(&self) -> Value {
        if self.failed {
            return json!({ "ok": false, "error": self.text });
        }
        let mut v = json!({ "ok": true, "text": self.text });
        if let Some(p) = &self.picture {
            v["picture"] = json!({ "mime": p.mime, "data": p.data });
        }
        v
    }

    pub fn from_value(v: &Value) -> ToolReply {
        let s = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
        if v["ok"] != json!(true) {
            let error = s(v, "error");
            return ToolReply::fail(if error.is_empty() {
                "Beekumi refused it.".into()
            } else {
                error
            });
        }
        ToolReply {
            text: s(v, "text"),
            picture: v.get("picture").map(|p| Picture {
                mime: s(p, "mime"),
                data: s(p, "data"),
            }),
            failed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_and_its_answer_survive_the_trip() {
        let call = ToolCall {
            pane: "p-1".into(),
            key: "k".into(),
            set: "preview".into(),
            tool: "click".into(),
            args: json!({ "ref": "e1" }),
        };
        assert!(ToolCall::parse(&call.body()) == Some(call.clone()));
        let mut bad = call.body();
        bad["args"] = json!([1]);
        assert!(ToolCall::parse(&bad).is_none());
        bad = call.body();
        bad.as_object_mut().unwrap().remove("key");
        assert!(ToolCall::parse(&bad).is_none());

        let mut r = ToolReply::ok("done");
        r.picture = Some(Picture {
            mime: "image/png".into(),
            data: "AA==".into(),
        });
        assert_eq!(ToolReply::from_value(&r.to_value()), r);
        let no = ToolReply::fail("No.");
        assert_eq!(ToolReply::from_value(&no.to_value()), no);
        assert!(ToolReply::from_value(&json!({})).failed);
    }

    #[test]
    fn tool_names_are_plain_and_their_schemas_objects() {
        for set in SETS {
            for t in set.tools {
                let name = format!("{}_{}", set.id, t.name);
                assert!(name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
                assert_eq!((t.schema)()["type"], "object", "{name}");
            }
        }
    }
}

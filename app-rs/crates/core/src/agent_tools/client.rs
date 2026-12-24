//! The agent's end of the tools (#281): `wraithgrid mcp`, `wraithgrid preview <action>` and a
//! coordinator's `wraithgrid team <command>` (`team.rs`), run
//! in the app's own binary by a process inside a pane. Each call is one short connection to the
//! background host, so the MCP server outlives a restart of either side.

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;

use base64::Engine as _;
use serde_json::Value;

use super::{set_of, team, ToolCall, ToolReply, ASK_NAME, KEY_VAR, PANE_VAR};
use crate::cli::Connect;
use crate::host::client::HostConnection;
use crate::host::protocol::ClientFrame;

/// Reads an environment variable.
type Env = Box<dyn Fn(&str) -> Option<String>>;

pub struct ClientDeps {
    pub connect: Connect,
    pub read_token: Box<dyn Fn() -> std::io::Result<String>>,
    pub env: Env,
    pub app_version: String,
}

/// `wraithgrid mcp`, `wraithgrid team`, or a tool set's command (`wraithgrid preview`).
pub fn is_tool_command(arg: Option<&str>) -> bool {
    arg.is_some_and(|a| a == "mcp" || a == team::TEAM_ASK || set_of(a).is_some())
}

/// Runs the command; the exit status is the `wraithgrid` command's (0 done, 1 failed, 2 usage).
pub fn run(
    argv: &[String],
    deps: &ClientDeps,
    input: impl BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let command = argv.first().map(String::as_str).unwrap_or_default();
    if command == "mcp" {
        super::mcp::serve(input, out, &deps.app_version, &|set, tool, args| {
            call(deps, set, tool, args)
        });
        return 0;
    }
    if command == team::TEAM_ASK {
        return team::run(&argv[1..], deps, out, err);
    }
    let Some(set) = set_of(command) else { return 2 };
    if matches!(
        argv.get(1).map(String::as_str),
        None | Some("help" | "--help")
    ) {
        let _ = writeln!(out, "{}", set.cli_help);
        return 0;
    }
    let asked = match (set.parse_cli)(&argv[1..]) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(err, "wraithgrid: {e}\n\n{}", set.cli_help);
            return 2;
        }
    };
    let r = call(deps, set.id, &asked.tool, asked.args);
    if r.failed {
        let _ = writeln!(err, "wraithgrid: {}", r.text);
        return 1;
    }
    let _ = writeln!(out, "{}", r.text);
    let Some(p) = r.picture else { return 0 };
    let ext = if p.mime == "image/jpeg" { "jpg" } else { "png" };
    let file = asked.out.map(PathBuf::from).unwrap_or_else(|| {
        std::env::temp_dir().join(format!(
            "wraithgrid-{}-{}.{ext}",
            set.id,
            crate::ids::new_id("shot")
        ))
    });
    let saved = base64::engine::general_purpose::STANDARD
        .decode(p.data)
        .map_err(|e| e.to_string())
        .and_then(|bytes| std::fs::write(&file, bytes).map_err(|e| e.to_string()));
    match saved {
        Ok(()) => {
            let _ = writeln!(out, "Saved to {}", file.display());
            0
        }
        Err(e) => {
            let _ = writeln!(err, "wraithgrid: {}: {e}", file.display());
            1
        }
    }
}

/// One call to the window, through the host.
pub fn call(deps: &ClientDeps, set: &str, tool: &str, args: Value) -> ToolReply {
    let var = |k: &str| (deps.env)(k).filter(|v| !v.is_empty());
    let (Some(pane), Some(key)) = (var(PANE_VAR), var(KEY_VAR)) else {
        return ToolReply::fail(
            "These tools work only inside a chat or terminal that Wraithgrid started.",
        );
    };
    let call = ToolCall {
        pane,
        key,
        set: set.into(),
        tool: tool.into(),
        args,
    };
    match ask(deps, ASK_NAME, call.body()) {
        Ok(v) => ToolReply::from_value(&v),
        Err(e) => ToolReply::fail(e),
    }
}

/// One named request to the window through the host, and its answer as it came.
pub(super) fn ask(deps: &ClientDeps, name: &str, body: Value) -> Result<Value, String> {
    let stream = (deps.connect)().map_err(|_| "Wraithgrid is not open.".to_string())?;
    let token = (deps.read_token)().map_err(|e| e.to_string())?;
    let c = HostConnection::open(
        stream,
        token.trim(),
        &deps.app_version,
        "tool",
        Box::new(|_| {}),
        Box::new(|| {}),
        Duration::from_secs(5),
    )
    .map_err(|e| {
        // A host from before the tools drops the role it doesn't know without a word.
        if e.ends_with("closed the connection.") {
            "The background host is from an older Wraithgrid. Quit Wraithgrid, stopping its \
             agents, and open it again."
                .into()
        } else {
            e
        }
    })?;
    let r = c.request(|id| ClientFrame::Ask {
        id,
        name: name.into(),
        body,
    });
    c.close();
    Ok(r.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn deps(env: &'static [(&'static str, &'static str)]) -> ClientDeps {
        ClientDeps {
            connect: Box::new(|| Err(std::io::Error::other("nothing listens"))),
            read_token: Box::new(|| Ok("t".into())),
            env: Box::new(move |k| {
                env.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }),
            app_version: "1".into(),
        }
    }

    fn run_in(env: &'static [(&'static str, &'static str)], argv: &[&str]) -> (i32, String) {
        let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        let (mut out, mut err) = (vec![], vec![]);
        let code = run(&argv, &deps(env), &b""[..], &mut out, &mut err);
        out.extend(err);
        (code, String::from_utf8(out).unwrap())
    }

    #[test]
    fn it_needs_a_pane_and_its_key() {
        let (code, text) = run_in(&[(PANE_VAR, "p-1")], &["preview", "read"]);
        assert_eq!(code, 1);
        assert!(text.contains("only inside a chat or terminal"), "{text}");
        let (code, text) = run_in(&[(PANE_VAR, "p-1"), (KEY_VAR, "k")], &["preview", "read"]);
        assert_eq!(code, 1);
        assert!(text.contains("not open"), "{text}");
    }

    #[test]
    fn wrong_words_get_the_help() {
        assert_eq!(run_in(&[], &["preview", "explode"]).0, 2);
        assert_eq!(run_in(&[], &["preview", "click"]).0, 2);
        let (code, text) = run_in(&[], &["preview"]);
        assert!(code == 0 && text.contains("wraithgrid preview"), "{text}");
        assert!(is_tool_command(Some("mcp")) && is_tool_command(Some("preview")));
        assert!(!is_tool_command(Some("list")) && !is_tool_command(None));
    }

    /// The host's side of one call, played over a socket pair.
    #[cfg(unix)]
    #[test]
    fn a_call_says_which_pane_asks_and_prints_the_answer() {
        use std::io::BufReader;
        use std::os::unix::net::UnixStream;
        let (ours, theirs) = UnixStream::pair().unwrap();
        let host = std::thread::spawn(move || {
            let mut lines = BufReader::new(theirs.try_clone().unwrap()).lines();
            let mut next =
                || -> Value { serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap() };
            let mut w = theirs;
            let hello = next();
            assert_eq!(hello["role"], "tool");
            writeln!(
                w,
                r#"{{"t":"welcome","protocol":1,"appVersion":"1","pid":2}}"#
            )
            .unwrap();
            let ask = next();
            writeln!(
                w,
                "{}",
                json!({ "t": "reply", "id": ask["id"], "reply": { "ok": true, "text": "Clicked." } })
            )
            .unwrap();
            ask
        });
        let mut d = deps(&[(PANE_VAR, "p-1"), (KEY_VAR, "k")]);
        let once = std::cell::RefCell::new(Some(ours));
        d.connect = Box::new(move || {
            let s = once.borrow_mut().take().unwrap();
            Ok((Box::new(s.try_clone()?), Box::new(s)))
        });
        let r = call(&d, "preview", "click", json!({ "ref": "e1" }));
        assert_eq!(r, ToolReply::ok("Clicked."));
        let ask = host.join().unwrap();
        assert_eq!(ask["name"], ASK_NAME);
        assert_eq!(
            ask["body"],
            json!({ "pane": "p-1", "key": "k", "set": "preview", "tool": "click", "args": { "ref": "e1" } })
        );
    }
}

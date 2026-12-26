//! MCP servers per CLI (#172; port target of `src/main/mcp.ts`). Each CLI keeps its servers in
//! its own place and format inside the account's config dir, which Wraithgrid never reads, so
//! listing, adding, removing and switching go through that CLI's own `mcp` command, run with
//! the account's env. What a CLI prints is parsed into rows that carry no secret: env and header
//! values are dropped, URLs and arguments are masked where they look like they hold a token.
//!
//! Checked against the installed CLIs (`--help`, and runs in scratch config dirs):
//! - claude 2.1.326: `mcp list` (text, health-checked), `mcp get <name>` (scope), `mcp add-json
//!   -s <user|project|local> <name> <json>`, `mcp remove <name> [-s scope]`; no enable/disable.
//! - codex 0.164.0: `mcp list --json`, `mcp add <name> [--env K=V]… -- <cmd> [args…]` or
//!   `--url <url>` (streamable HTTP only, no headers), `mcp remove <name>`; global only, no
//!   enable/disable command.
//! - agy 1.5.9: `mcp list` (table), `mcp add [--env K=V]… [--header 'K: V']… --type
//!   <stdio|http> <name> <cmd|url> [-- args…]`, `mcp remove|enable|disable <name>`; one config
//!   for the whole machine (agy has no per-account dir).

use std::sync::LazyLock;
use std::time::Duration;
use wraithgrid_i18n::{mark, t, tr};

use regex::Regex;
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::util::{js_len, js_slice};

/// The CLIs this version manages servers for; the others are left out (no command to check).
pub const MCP_CLIS: [&str; 3] = ["claude", "codex", "agy"];
/// `claude mcp list` health-checks every server.
pub const CHANGE_TIMEOUT: Duration = Duration::from_millis(30_000);
/// What a masked value reads as.
pub const MASK: &str = "•••";
const DETAIL_MAX: usize = 240;
const TARGET_MAX: usize = 600;
pub const ARGS_MAX: usize = 64;
pub const PAIRS_MAX: usize = 32;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// A new server's name: what claude accepts (letters, digits, `-`, `_`), never an option.
pub static NEW_NAME: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z0-9_][A-Za-z0-9_-]{0,63}$"));
/// A listed server's name that may be passed back to its CLI (codex also allows dots).
pub static LISTED_NAME: LazyLock<Regex> =
    LazyLock::new(|| re(r"^[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}$"));
static ENV_KEY: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z_][A-Za-z0-9_]{0,127}$"));
static HEADER_KEY: LazyLock<Regex> = LazyLock::new(|| re(r"^[A-Za-z0-9!#$%&'*+.^_`|~-]{1,128}$"));
/// A word that says the value next to it is a secret.
static SECRET_WORD: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)token|secret|passw|pwd|api[-_]?key|apikey|auth|bearer|credential|private[-_]?key|access[-_]?key|session|cookie",
    )
});
/// A value shaped like a well-known token.
static SECRET_SHAPE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(?:ghp_|gho_|ghu_|ghs_|ghr_|github_pat_|sk-|sk_|xox[abprs]-|AKIA|glpat-|hf_|npm_|pat_|Bearer\s)\S{6,}",
    )
});
static URL_IN_TEXT: LazyLock<Regex> = LazyLock::new(|| re(r"https?://[^\s'\x22<>]+"));
/// `name: target - status` as `claude mcp list` prints it.
static CLAUDE_LINE: LazyLock<Regex> = LazyLock::new(|| re(r"^(.+?): (.*) - ([✓✔✘✗×⏸!○◯△⚠-] .*)$"));
static CLAUDE_KIND: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)^(.*) \((HTTP|SSE|WS|WebSocket|stdio)\)$"));
static AGY_ROW: LazyLock<Regex> = LazyLock::new(|| re(r"^(\S+)\s+(\S+)\s+(\S+)\s+(.*)$"));

/// One server as a CLI reports it, without its secrets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServer {
    pub name: String,
    /// stdio, http, sse or ws.
    pub transport: String,
    /// The command and its arguments, or the URL; masked.
    pub target: String,
    /// user, project, local, connector (claude.ai) or plugin (from a mod).
    pub scope: String,
    /// Where the CLI says: codex and agy do, claude does not.
    pub enabled: Option<bool>,
    /// connected, failed, needs-auth, pending or disabled, where the CLI reports one.
    pub status: Option<String>,
    /// The CLI's own words about it (masked, one line).
    pub detail: Option<String>,
    /// Names only, never values.
    pub env_keys: Vec<String>,
    pub header_keys: Vec<String>,
    /// Its CLI can remove it (connectors and mod servers are not Wraithgrid's to remove).
    pub removable: bool,
    /// Its CLI has an enable/disable command for it.
    pub toggleable: bool,
}

/// A server the Add dialog asks for. Secrets live here only until the CLI has them.
#[derive(Clone, PartialEq, Eq)]
pub struct NewServer {
    pub name: String,
    pub transport: String,
    pub command: String,
    pub args: Vec<String>,
    pub url: String,
    pub env: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
}

impl std::fmt::Debug for NewServer {
    /// Never prints a value: a debug line can end up in a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewServer")
            .field("name", &self.name)
            .field("transport", &self.transport)
            .field("env", &self.env.iter().map(|(k, _)| k).collect::<Vec<_>>())
            .field(
                "headers",
                &self.headers.iter().map(|(k, _)| k).collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

fn plain(s: &str, max: usize) -> bool {
    js_len(s) <= max && !s.contains(['\0', '\r', '\n'])
}

/// An https or http URL without credentials in it.
fn web_url(raw: &str) -> bool {
    if js_len(raw) > 2048 {
        return false;
    }
    match url::Url::parse(raw) {
        Ok(u) => matches!(u.scheme(), "http" | "https") && u.host_str().is_some(),
        Err(_) => false,
    }
}

fn pairs(v: Option<&Value>, key_ok: &Regex, what: &str) -> Result<Vec<(String, String)>, String> {
    let Some(v) = v else { return Ok(Vec::new()) };
    let list = v.as_array().ok_or(t!("Invalid {what}", what = what))?;
    if list.len() > PAIRS_MAX {
        return Err(t!("Too many {what}", what = what));
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for item in list {
        let key = item.get("key").and_then(Value::as_str).unwrap_or("");
        let value = item.get("value").and_then(Value::as_str).unwrap_or("");
        if !key_ok.is_match(key) || !plain(value, 8192) {
            return Err(t!(
                "Invalid {what}: {key}",
                what = what,
                key = js_slice(key, 60)
            ));
        }
        if out.iter().any(|(k, _)| k == key) {
            return Err(t!("{key} is set twice", key = key));
        }
        out.push((key.to_string(), value.to_string()));
    }
    Ok(out)
}

impl NewServer {
    /// What zod checks in the TS: the payload of `mcp:add`'s `server`.
    pub fn from_json(v: &Value) -> Result<Self, String> {
        let s = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let name = s("name");
        if !NEW_NAME.is_match(&name) {
            return Err(t!("Name: letters, digits, - and _ only (up to 64)").into());
        }
        let transport = s("transport");
        let mut server = NewServer {
            name,
            transport: transport.clone(),
            command: String::new(),
            args: Vec::new(),
            url: String::new(),
            env: pairs(v.get("env"), &ENV_KEY, t!("environment variable"))?,
            headers: pairs(v.get("headers"), &HEADER_KEY, t!("header"))?,
        };
        match transport.as_str() {
            "stdio" => {
                let command = s("command");
                if command.is_empty() || command.starts_with('-') || !plain(&command, 1024) {
                    return Err(t!("Command: a program to run").into());
                }
                let args = match v.get("args") {
                    None => Vec::new(),
                    Some(a) => a
                        .as_array()
                        .filter(|a| a.len() <= ARGS_MAX)
                        .ok_or(t!("Too many arguments"))?
                        .iter()
                        .map(|x| x.as_str().filter(|x| plain(x, 4096)).map(String::from))
                        .collect::<Option<Vec<_>>>()
                        .ok_or(t!("Invalid argument"))?,
                };
                if !server.headers.is_empty() {
                    return Err(t!("Headers are for http and sse servers").into());
                }
                server.command = command;
                server.args = args;
            }
            "http" | "sse" => {
                let url = s("url");
                if !web_url(&url) {
                    return Err(t!("URL: an http or https address").into());
                }
                if !server.env.is_empty() {
                    return Err(t!("Environment variables are for stdio servers").into());
                }
                server.url = url;
            }
            _ => return Err(t!("Transport: stdio, http or sse").into()),
        }
        Ok(server)
    }

    /// Every value that must never reach the screen or a log.
    pub fn secrets(&self) -> Vec<&str> {
        self.env
            .iter()
            .chain(&self.headers)
            .map(|(_, v)| v.as_str())
            .filter(|v| v.chars().count() >= 3)
            .collect()
    }
}

/// Whether `cli` can take this server at `scope` (`user` or `project`), or why not.
pub fn check_support(cli: &str, server: &NewServer, scope: &str) -> Result<(), String> {
    match cli {
        "claude" => Ok(()),
        "codex" | "agy" if scope == "project" => {
            Err(t!("{cli} has no project-scoped servers", cli = cli))
        }
        "codex" if server.transport == "sse" => Err(t!("codex has no SSE servers").into()),
        "codex" if !server.headers.is_empty() => {
            Err(t!("codex mcp add takes no headers (use a bearer token variable in codex)").into())
        }
        "agy" if server.transport == "sse" => Err(t!("agy has no SSE servers").into()),
        "codex" | "agy" => Ok(()),
        _ => Err(t!("{cli} servers are not managed here yet", cli = cli)),
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

/// The command that lists `cli`'s servers.
pub fn list_args(cli: &str) -> Vec<String> {
    match cli {
        "codex" => strings(&["mcp", "list", "--json"]),
        _ => strings(&["mcp", "list"]),
    }
}

/// The command that adds `server` for `cli` (after `check_support`).
pub fn add_args(cli: &str, server: &NewServer, scope: &str) -> Result<Vec<String>, String> {
    check_support(cli, server, scope)?;
    let stdio = server.transport == "stdio";
    let mut args = strings(&["mcp"]);
    match cli {
        "claude" => {
            let obj = |pairs: &[(String, String)]| -> Map<String, Value> {
                pairs
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect()
            };
            let spec = if stdio {
                json!({ "type": "stdio", "command": server.command, "args": server.args, "env": obj(&server.env) })
            } else {
                json!({ "type": server.transport, "url": server.url, "headers": obj(&server.headers) })
            };
            let scope = if scope == "project" {
                "project"
            } else {
                "user"
            };
            args.extend(strings(&["add-json", "-s", scope, &server.name]));
            args.push(spec.to_string());
        }
        "codex" => {
            args.extend(strings(&["add", &server.name]));
            if stdio {
                for (k, v) in &server.env {
                    args.extend(["--env".to_string(), format!("{k}={v}")]);
                }
                args.extend(["--".to_string(), server.command.clone()]);
                args.extend(server.args.iter().cloned());
            } else {
                args.extend(["--url".to_string(), server.url.clone()]);
            }
        }
        "agy" => {
            args.push("add".into());
            for (k, v) in &server.env {
                args.extend(["--env".to_string(), format!("{k}={v}")]);
            }
            for (k, v) in &server.headers {
                args.extend(["--header".to_string(), format!("{k}: {v}")]);
            }
            args.extend(strings(&["--type", if stdio { "stdio" } else { "http" }]));
            args.push(server.name.clone());
            if stdio {
                args.extend(["--".to_string(), server.command.clone()]);
                args.extend(server.args.iter().cloned());
            } else {
                args.push(server.url.clone());
            }
        }
        _ => return Err(t!("{cli} servers are not managed here yet", cli = cli)),
    }
    Ok(args)
}

/// The command that removes a listed server, or None when its name cannot be passed safely.
pub fn remove_args(cli: &str, name: &str, scope: &str) -> Option<Vec<String>> {
    if !LISTED_NAME.is_match(name) || !MCP_CLIS.contains(&cli) {
        return None;
    }
    let mut args = strings(&["mcp", "remove", name]);
    if cli == "claude" && matches!(scope, "project" | "local") {
        args.extend(strings(&["-s", scope]));
    }
    Some(args)
}

/// The command that switches a server on or off; only agy has one.
pub fn toggle_args(cli: &str, name: &str, enabled: bool) -> Option<Vec<String>> {
    (cli == "agy" && LISTED_NAME.is_match(name))
        .then(|| strings(&["mcp", if enabled { "enable" } else { "disable" }, name]))
}

/// `claude mcp get <name>`, read only for its scope.
pub fn get_args(name: &str) -> Option<Vec<String>> {
    LISTED_NAME
        .is_match(name)
        .then(|| strings(&["mcp", "get", name]))
}

// ---- Masking ----------------------------------------------------------------------------

/// A URL with any user info and every query value masked; the fragment dropped.
pub fn mask_url(raw: &str) -> String {
    let Ok(u) = url::Url::parse(raw) else {
        return mask_words(raw);
    };
    let Some(host) = u.host_str() else {
        return MASK.to_string();
    };
    let mut out = format!("{}://", u.scheme());
    if !u.username().is_empty() || u.password().is_some() {
        out.push_str(MASK);
        out.push('@');
    }
    out.push_str(host);
    if let Some(port) = u.port() {
        out.push_str(&format!(":{port}"));
    }
    out.push_str(u.path());
    if let Some(q) = u.query() {
        let masked: Vec<String> = q
            .split('&')
            .map(|kv| match kv.split_once('=') {
                Some((k, v)) if !v.is_empty() => format!("{k}={MASK}"),
                _ => kv.to_string(),
            })
            .collect();
        out.push('?');
        out.push_str(&masked.join("&"));
    }
    out
}

/// Arguments with anything that looks like a secret masked: a `key=value` whose key says so,
/// the value after a `--token`-like flag, a well-known token shape, a URL's query values.
pub fn mask_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut after_secret_flag = false;
    for a in args {
        let flagged = std::mem::take(&mut after_secret_flag);
        let masked = if a.starts_with("http://") || a.starts_with("https://") {
            mask_url(a)
        } else if SECRET_SHAPE.is_match(a) {
            MASK.to_string()
        } else if let Some((k, v)) = a.split_once('=').filter(|(_, v)| !v.is_empty()) {
            if SECRET_WORD.is_match(k) || SECRET_SHAPE.is_match(v) {
                format!("{k}={MASK}")
            } else {
                a.clone()
            }
        } else if flagged && !a.starts_with('-') {
            MASK.to_string()
        } else {
            after_secret_flag = a.starts_with('-') && SECRET_WORD.is_match(a);
            a.clone()
        };
        out.push(masked);
    }
    out
}

/// Free text (a CLI's remark) with URLs and token-shaped words masked.
pub fn mask_words(text: &str) -> String {
    let urls = URL_IN_TEXT.replace_all(text, |c: &regex::Captures<'_>| mask_url(&c[0]));
    let words: Vec<String> = urls.split(' ').map(|w| w.to_string()).collect();
    mask_args(&words).join(" ")
}

/// A target line (command and args joined by spaces, as claude and agy print it), masked.
fn mask_line(line: &str, transport: &str) -> String {
    let line = line.trim();
    let masked = if transport == "stdio" {
        let words: Vec<String> = line.split(' ').map(String::from).collect();
        mask_args(&words).join(" ")
    } else {
        mask_url(line)
    };
    js_slice(&masked, TARGET_MAX)
}

/// An error a CLI gave for a command that carried `secrets`: each one replaced, raw and as
/// JSON writes it, so the message can be shown and logged.
pub fn scrub(message: &str, secrets: &[&str]) -> String {
    let mut out = message.to_string();
    for s in secrets {
        let json = Value::String(s.to_string()).to_string();
        let escaped = &json[1..json.len() - 1];
        for form in [*s, escaped] {
            if !form.is_empty() {
                out = out.replace(form, MASK);
            }
        }
    }
    js_slice(&out, 400)
}

// ---- Lists ------------------------------------------------------------------------------

fn status_of(text: &str) -> Option<&'static str> {
    let t = text.to_lowercase();
    if t.contains("needs auth") {
        Some("needs-auth")
    } else if t.contains("pending approval") {
        Some("pending")
    } else if t.contains("disabled") {
        Some("disabled")
    } else if t.contains("failed to connect")
        || t.contains("not configured")
        || t.starts_with(['✘', '✗', '×'])
    {
        Some("failed")
    } else if t.contains("connected") {
        Some("connected")
    } else {
        None
    }
}

/// The remark after a status glyph, masked and on one line.
fn detail_of(status: &str) -> Option<String> {
    let text = status
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim();
    (!text.is_empty()).then(|| js_slice(&mask_words(text), DETAIL_MAX))
}

/// Reads `claude mcp list`. Lines that are not a server are skipped.
pub fn parse_claude_list(stdout: &str) -> Vec<McpServer> {
    stdout
        .lines()
        .filter_map(|line| {
            let c = CLAUDE_LINE.captures(line.trim_end())?;
            let name = c.get(1)?.as_str().trim();
            if name.is_empty() || js_len(name) > 128 {
                return None;
            }
            let target = c.get(2)?.as_str();
            let status = c.get(3)?.as_str();
            let (target, transport) = match CLAUDE_KIND.captures(target) {
                Some(k) => {
                    let kind = k[2].to_lowercase();
                    let kind = if kind == "websocket" {
                        "ws".into()
                    } else {
                        kind
                    };
                    (k[1].to_string(), kind)
                }
                None => (target.to_string(), "stdio".to_string()),
            };
            let status_kind = status_of(status);
            let scope = if name.starts_with("claude.ai ") {
                "connector"
            } else if name.starts_with("plugin:") {
                "plugin"
            } else if status_kind == Some("pending") {
                "project"
            } else {
                "user"
            };
            let removable = matches!(scope, "user" | "project") && LISTED_NAME.is_match(name);
            Some(McpServer {
                name: name.to_string(),
                target: mask_line(&target, &transport),
                transport,
                scope: scope.into(),
                enabled: None,
                status: status_kind.map(String::from),
                detail: detail_of(status),
                env_keys: Vec::new(),
                header_keys: Vec::new(),
                removable,
                toggleable: false,
            })
        })
        .collect()
}

/// The scope `claude mcp get` names ("Scope: Local config …"); nothing else is read from it.
pub fn parse_claude_scope(stdout: &str) -> Option<String> {
    let line = stdout
        .lines()
        .map(str::trim)
        .find_map(|l| l.strip_prefix("Scope:"))?
        .trim()
        .to_lowercase();
    [
        "local",
        "project",
        "user",
        "dynamic",
        "enterprise",
        "managed",
    ]
    .into_iter()
    .find(|s| line.starts_with(s))
    .map(String::from)
}

fn keys(v: Option<&Value>) -> Vec<String> {
    let mut out: Vec<String> = match v {
        Some(Value::Object(o)) => o.keys().cloned().collect(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect(),
        _ => Vec::new(),
    };
    out.retain(|k| js_len(k) <= 128);
    out.truncate(PAIRS_MAX);
    out
}

/// Reads `codex mcp list --json`. Env and header values are never kept.
pub fn parse_codex_list(stdout: &str) -> Result<Vec<McpServer>, String> {
    const NONE: &str = mark!("codex printed no server list");
    let start = stdout.find('[').ok_or(tr(NONE))?;
    let raw: Value = serde_json::from_str(&stdout[start..]).map_err(|e| e.to_string())?;
    let list = raw.as_array().ok_or(tr(NONE))?;
    Ok(list
        .iter()
        .filter_map(|o| {
            let name = o.get("name")?.as_str()?;
            if name.is_empty() || js_len(name) > 128 {
                return None;
            }
            let t = o.get("transport")?;
            let kind = t.get("type").and_then(Value::as_str).unwrap_or("");
            let enabled = o.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let (transport, target, env_keys, mut header_keys) = if kind == "stdio" {
                let mut line = vec![t.get("command")?.as_str()?.to_string()];
                if let Some(args) = t.get("args").and_then(Value::as_array) {
                    line.extend(args.iter().filter_map(Value::as_str).map(String::from));
                }
                let mut env = keys(t.get("env"));
                env.extend(keys(t.get("env_vars")));
                let target = js_slice(&mask_args(&line).join(" "), TARGET_MAX);
                ("stdio", target, env, Vec::new())
            } else {
                let url = t.get("url")?.as_str()?;
                let mut headers = keys(t.get("http_headers"));
                headers.extend(keys(t.get("env_http_headers")));
                (
                    "http",
                    js_slice(&mask_url(url), TARGET_MAX),
                    Vec::new(),
                    headers,
                )
            };
            let bearer = t.get("bearer_token_env_var").and_then(Value::as_str);
            if bearer.is_some() {
                header_keys.push("Authorization".into());
            }
            let auth = o.get("auth_status").and_then(Value::as_str).unwrap_or("");
            let status = if !enabled {
                Some("disabled")
            } else if auth == "not_logged_in" {
                Some("needs-auth")
            } else {
                None
            };
            let detail = o
                .get("disabled_reason")
                .and_then(Value::as_str)
                .map(|r| js_slice(&mask_words(r), DETAIL_MAX))
                .or_else(|| {
                    bearer.map(|b| js_slice(&t!("bearer token from ${b}", b = b), DETAIL_MAX))
                });
            Some(McpServer {
                name: name.to_string(),
                transport: transport.into(),
                target,
                scope: "user".into(),
                enabled: Some(enabled),
                status: status.map(String::from),
                detail,
                env_keys,
                header_keys,
                removable: LISTED_NAME.is_match(name),
                toggleable: false,
            })
        })
        .collect())
}

/// Reads `agy mcp list` (a NAME TYPE STATUS COMMAND/URL table).
pub fn parse_agy_list(stdout: &str) -> Vec<McpServer> {
    let mut lines = stdout
        .lines()
        .skip_while(|l| !l.trim_start().starts_with("NAME"));
    if lines.next().is_none() {
        return Vec::new();
    }
    lines
        .filter_map(|line| {
            let c = AGY_ROW.captures(line.trim())?;
            let name = &c[1];
            if js_len(name) > 128 {
                return None;
            }
            let transport = match c[2].to_lowercase().as_str() {
                "http" => "http",
                "sse" => "sse",
                _ => "stdio",
            };
            let on = !c[3].eq_ignore_ascii_case("disabled");
            Some(McpServer {
                name: name.to_string(),
                transport: transport.into(),
                target: mask_line(&c[4], transport),
                scope: "user".into(),
                enabled: Some(on),
                status: (!on).then(|| "disabled".to_string()),
                detail: None,
                env_keys: Vec::new(),
                header_keys: Vec::new(),
                removable: LISTED_NAME.is_match(name),
                toggleable: LISTED_NAME.is_match(name),
            })
        })
        .collect()
}

/// Reads what `list_args(cli)` printed.
pub fn parse_list(cli: &str, stdout: &str) -> Result<Vec<McpServer>, String> {
    match cli {
        "claude" => Ok(parse_claude_list(stdout)),
        "codex" => parse_codex_list(stdout),
        "agy" => Ok(parse_agy_list(stdout)),
        _ => Err(t!("{cli} servers are not managed here yet", cli = cli)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(v: Value) -> NewServer {
        NewServer::from_json(&v).expect("valid")
    }

    fn stdio() -> NewServer {
        server(json!({
            "name": "files", "transport": "stdio", "command": "npx",
            "args": ["-y", "@mcp/fs", "/work"],
            "env": [{ "key": "API_KEY", "value": "sekrit-123" }]
        }))
    }

    fn http() -> NewServer {
        server(json!({
            "name": "sentry", "transport": "http", "url": "https://mcp.example.com/mcp",
            "headers": [{ "key": "Authorization", "value": "Bearer sekrit-456" }]
        }))
    }

    #[test]
    fn new_server_checks_every_field() {
        let bad = |v: Value| NewServer::from_json(&v).unwrap_err();
        assert!(
            bad(json!({ "name": "-x", "transport": "stdio", "command": "a" })).contains("Name")
        );
        assert!(
            bad(json!({ "name": "a b", "transport": "stdio", "command": "a" })).contains("Name")
        );
        assert!(
            bad(json!({ "name": "a", "transport": "stdio", "command": "--evil" }))
                .contains("Command")
        );
        assert!(
            bad(json!({ "name": "a", "transport": "ws", "url": "https://x" }))
                .contains("Transport")
        );
        assert!(
            bad(json!({ "name": "a", "transport": "http", "url": "file:///etc" })).contains("URL")
        );
        assert!(
            bad(json!({ "name": "a", "transport": "stdio", "command": "a",
            "env": [{ "key": "1X", "value": "v" }] }))
            .contains("environment")
        );
        assert!(bad(
            json!({ "name": "a", "transport": "http", "url": "https://x",
            "headers": [{ "key": "X", "value": "a\r\nInjected: 1" }] })
        )
        .contains("header"));
        assert!(
            bad(json!({ "name": "a", "transport": "stdio", "command": "a",
            "env": [{ "key": "K", "value": "1" }, { "key": "K", "value": "2" }] }))
            .contains("twice")
        );
        assert!(bad(
            json!({ "name": "a", "transport": "http", "url": "https://x",
            "env": [{ "key": "K", "value": "1" }] })
        )
        .contains("stdio"));
        // The debug form names keys, never values.
        let dbg = format!("{:?}", stdio());
        assert!(dbg.contains("API_KEY") && !dbg.contains("sekrit"));
        assert_eq!(stdio().secrets(), vec!["sekrit-123"]);
    }

    #[test]
    fn claude_adds_through_add_json_with_the_scope() {
        let args = add_args("claude", &stdio(), "user").unwrap();
        assert_eq!(&args[..5], &["mcp", "add-json", "-s", "user", "files"]);
        let spec: Value = serde_json::from_str(&args[5]).unwrap();
        assert_eq!(
            spec,
            json!({ "type": "stdio", "command": "npx", "args": ["-y", "@mcp/fs", "/work"],
                    "env": { "API_KEY": "sekrit-123" } })
        );
        let args = add_args("claude", &http(), "project").unwrap();
        assert_eq!(&args[..4], &["mcp", "add-json", "-s", "project"]);
        let spec: Value = serde_json::from_str(&args[5]).unwrap();
        assert_eq!(spec["type"], "http");
        assert_eq!(spec["headers"]["Authorization"], "Bearer sekrit-456");
    }

    #[test]
    fn codex_adds_stdio_and_http_without_headers_or_projects() {
        assert_eq!(
            add_args("codex", &stdio(), "user").unwrap(),
            strings(&[
                "mcp",
                "add",
                "files",
                "--env",
                "API_KEY=sekrit-123",
                "--",
                "npx",
                "-y",
                "@mcp/fs",
                "/work"
            ])
        );
        let mut plain_http = http();
        plain_http.headers.clear();
        assert_eq!(
            add_args("codex", &plain_http, "user").unwrap(),
            strings(&[
                "mcp",
                "add",
                "sentry",
                "--url",
                "https://mcp.example.com/mcp"
            ])
        );
        assert!(add_args("codex", &http(), "user")
            .unwrap_err()
            .contains("headers"));
        assert!(add_args("codex", &stdio(), "project")
            .unwrap_err()
            .contains("project"));
        let mut sse = plain_http;
        sse.transport = "sse".into();
        assert!(add_args("codex", &sse, "user").unwrap_err().contains("SSE"));
    }

    #[test]
    fn agy_puts_flags_before_the_name() {
        assert_eq!(
            add_args("agy", &stdio(), "user").unwrap(),
            strings(&[
                "mcp",
                "add",
                "--env",
                "API_KEY=sekrit-123",
                "--type",
                "stdio",
                "files",
                "--",
                "npx",
                "-y",
                "@mcp/fs",
                "/work"
            ])
        );
        assert_eq!(
            add_args("agy", &http(), "user").unwrap(),
            strings(&[
                "mcp",
                "add",
                "--header",
                "Authorization: Bearer sekrit-456",
                "--type",
                "http",
                "sentry",
                "https://mcp.example.com/mcp"
            ])
        );
        assert!(add_args("gemini", &stdio(), "user").is_err());
    }

    #[test]
    fn remove_and_toggle_take_only_safe_names() {
        assert_eq!(
            remove_args("claude", "files", "user").unwrap(),
            strings(&["mcp", "remove", "files"])
        );
        assert_eq!(
            remove_args("claude", "files", "project").unwrap(),
            strings(&["mcp", "remove", "files", "-s", "project"])
        );
        assert_eq!(
            remove_args("codex", "a.b", "user").unwrap(),
            strings(&["mcp", "remove", "a.b"])
        );
        assert!(remove_args("claude", "--all", "user").is_none());
        assert!(remove_args("claude", "claude.ai Gmail", "connector").is_none());
        assert_eq!(
            toggle_args("agy", "web", false).unwrap(),
            strings(&["mcp", "disable", "web"])
        );
        assert!(toggle_args("claude", "web", false).is_none());
    }

    // Real `claude mcp list` output (2.1.326, scratch config dir), plus a connector and a mod's.
    const CLAUDE_LIST: &str = "Checking MCP server health…\n\n\
        demo: /bin/true one --token abc123 - ✘ Failed to connect — CONNECTION_CLOSED: Connection closed\n\
        web: https://u:p@example.invalid/mcp?key=sekrit (HTTP) - ✓ Connected\n\
        proj: /bin/echo hi - ⏸ Pending approval (run `claude` to approve)\n\
        loc: https://example.invalid/sse (SSE) - ! Needs authentication\n\
        claude.ai Gmail: https://gmail.mcp.claude.com/mcp - ✓ Connected\n\
        plugin:design:figma: https://mcp.figma.com/mcp (HTTP) - ! Needs authentication\n";

    #[test]
    fn claude_list_reads_each_line_and_masks_targets() {
        let list = parse_claude_list(CLAUDE_LIST);
        let names: Vec<_> = list.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "demo",
                "web",
                "proj",
                "loc",
                "claude.ai Gmail",
                "plugin:design:figma"
            ]
        );
        assert_eq!(list[0].transport, "stdio");
        assert_eq!(list[0].target, "/bin/true one --token •••");
        assert_eq!(list[0].status.as_deref(), Some("failed"));
        assert_eq!(
            list[0].detail.as_deref(),
            Some("Failed to connect — CONNECTION_CLOSED: Connection closed")
        );
        assert_eq!(list[1].transport, "http");
        assert_eq!(list[1].target, "https://•••@example.invalid/mcp?key=•••");
        assert_eq!(list[1].status.as_deref(), Some("connected"));
        assert_eq!(
            (list[2].scope.as_str(), list[2].status.as_deref()),
            ("project", Some("pending"))
        );
        assert_eq!(
            (list[3].transport.as_str(), list[3].status.as_deref()),
            ("sse", Some("needs-auth"))
        );
        assert!(list[0].removable && list[1].removable);
        assert_eq!(
            (list[4].scope.as_str(), list[4].removable),
            ("connector", false)
        );
        assert_eq!(
            (list[5].scope.as_str(), list[5].removable),
            ("plugin", false)
        );
        assert!(parse_claude_list(
            "No MCP servers configured. Use `claude mcp add` to add a server."
        )
        .is_empty());
    }

    #[test]
    fn claude_get_is_read_for_its_scope_only() {
        let out = "demo:\n  Scope: Local config (private to you in this project)\n  Status: ✓ Connected\n  Environment:\n    API_KEY=sekrit\n";
        assert_eq!(parse_claude_scope(out).as_deref(), Some("local"));
        assert_eq!(
            parse_claude_scope("x:\n  Scope: Project config (shared via .mcp.json)\n").as_deref(),
            Some("project")
        );
        assert_eq!(parse_claude_scope("nothing"), None);
    }

    // Real `codex mcp list --json` output (0.164.0, scratch CODEX_HOME).
    const CODEX_LIST: &str = r#"[
      { "name": "demo", "enabled": true, "disabled_reason": null,
        "transport": { "type": "stdio", "command": "/bin/true", "args": ["one", "API_TOKEN=abc"],
          "env": { "API_KEY": "sekrit123" }, "env_vars": ["HOME_VAR"], "cwd": null },
        "startup_timeout_sec": null, "tool_timeout_sec": null, "auth_status": "unsupported" },
      { "name": "web", "enabled": false, "disabled_reason": null,
        "transport": { "type": "streamable_http", "url": "https://example.invalid/mcp",
          "bearer_token_env_var": "MY_TOKEN", "http_headers": { "X-Key": "sekrit456" },
          "env_http_headers": null, "http_headers_helper": null },
        "auth_status": "bearer_token" },
      { "name": "oauth", "enabled": true, "transport": { "type": "streamable_http", "url": "https://o.example/mcp" },
        "auth_status": "not_logged_in" }
    ]"#;

    #[test]
    fn codex_list_keeps_names_of_env_and_headers_never_values() {
        let list = parse_codex_list(CODEX_LIST).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].target, "/bin/true one API_TOKEN=•••");
        assert_eq!(list[0].env_keys, ["API_KEY", "HOME_VAR"]);
        assert_eq!(list[0].enabled, Some(true));
        assert_eq!(list[0].status, None);
        assert_eq!(list[1].transport, "http");
        assert_eq!(list[1].header_keys, ["X-Key", "Authorization"]);
        assert_eq!(list[1].status.as_deref(), Some("disabled"));
        assert_eq!(
            list[1].detail.as_deref(),
            Some("bearer token from $MY_TOKEN")
        );
        assert_eq!(list[2].status.as_deref(), Some("needs-auth"));
        let shown = serde_json::to_string(&list).unwrap();
        assert!(!shown.contains("sekrit"));
        assert!(parse_codex_list("WARNING: x\n[]").unwrap().is_empty());
        assert!(parse_codex_list("no json").is_err());
    }

    // Real `agy mcp list` output (1.5.9, scratch HOME).
    const AGY_LIST: &str = "NAME  TYPE   STATUS    COMMAND/URL\n\
        demo  stdio  enabled   /bin/true one two\n\
        h2    http   enabled   https://example.invalid/x?key=abc\n\
        web   http   disabled  https://example.invalid/mcp\n";

    #[test]
    fn agy_list_reads_the_table() {
        let list = parse_agy_list(AGY_LIST);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].target, "/bin/true one two");
        assert_eq!(list[1].target, "https://example.invalid/x?key=•••");
        assert_eq!(
            (list[2].enabled, list[2].status.as_deref()),
            (Some(false), Some("disabled"))
        );
        assert!(list.iter().all(|s| s.toggleable && s.removable));
        assert!(parse_agy_list("No MCP servers configured.").is_empty());
    }

    #[test]
    fn masking_catches_the_usual_secret_shapes() {
        let m = |a: &[&str]| mask_args(&strings(a)).join(" ");
        assert_eq!(
            m(&["--api-key", "abc", "--port", "3"]),
            "--api-key ••• --port 3"
        );
        assert_eq!(m(&["ghp_abcdefghijkl"]), "•••");
        assert_eq!(
            m(&["PASSWORD=hunter2", "MODE=fast"]),
            "PASSWORD=••• MODE=fast"
        );
        assert_eq!(mask_url("https://h.example/p#frag"), "https://h.example/p");
        assert_eq!(
            mask_words("see https://h.example/?t=1 now"),
            "see https://h.example/?t=••• now"
        );
    }

    #[test]
    fn scrub_replaces_secrets_raw_and_json_escaped() {
        let msg =
            r#"Command failed: claude mcp add-json x {"env":{"K":"a\"b-secret"}} and a"b-secret"#;
        let out = scrub(msg, &["a\"b-secret"]);
        assert!(!out.contains("b-secret"), "{out}");
    }
}

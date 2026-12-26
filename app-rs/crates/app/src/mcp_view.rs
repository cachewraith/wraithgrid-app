//! MCP servers (`McpView.tsx`, #172; a Settings page): one list of the servers every claude,
//! codex and agy account has, read and changed through each account's own `mcp` command, and
//! an Add dialog that puts a server in several accounts at once. The work is the
//! `wraithgrid-mods` crate's `McpManager` (as `desktop-rs/src/ipc/mcp.rs` drives it), run off
//! the UI thread with each account's env. Env and header values are typed into masked fields,
//! handed to the CLI once and never shown again.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use wraithgrid_i18n::t;

use crate::switch::Switch;
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};

use crate::settings::screen::{
    self as ui, button, dialog_body, dialog_foot, dialog_head, dialog_layer, fa, field, hair, ic,
    icon_button, mu, provider_logo, z, Btn,
};
use wraithgrid_core::agent_cli::AgentCli;
use wraithgrid_core::config::{Account, Config};
use wraithgrid_mods::mcp::{check_support, MCP_CLIS};
use wraithgrid_mods::mods::{ClaudeCli, ClaudeRunner, RunOptions};
use wraithgrid_mods::{
    AccountServers, CliRunner, FailedAccount, McpDeps, McpManager, McpServer, NewServer,
};

/// The CLIs' binaries as this config resolves them; a missing one says so per run.
struct Clis(Vec<(&'static str, Option<ClaudeCli>)>);

impl CliRunner for Clis {
    fn run(&self, cli: &str, args: &[String], opts: &RunOptions<'_>) -> Result<String, String> {
        match self.0.iter().find(|(c, _)| *c == cli) {
            Some((_, Some(bin))) => bin.run(args, opts),
            _ => Err(t!(
                "{cli} was not found on PATH. Set its path in Settings.",
                cli = cli
            )),
        }
    }
}

/// A CLI's binary: claude's Settings override or the first on PATH; another CLI's own path
/// from Settings, else PATH (`panels::env::cli_binary`).
fn cli_binary(
    config: &Config,
    env: &std::collections::BTreeMap<String, String>,
    cli: &str,
) -> Option<std::path::PathBuf> {
    let cli = AgentCli::parse(cli)?;
    if cli == AgentCli::Claude {
        return crate::mods_glue::claude_binary(config, env);
    }
    let home = wraithgrid_core::paths::home_dir();
    let custom = config
        .settings
        .cli_paths
        .iter()
        .find(|(c, _)| *c == cli)
        .map(|(_, p)| p.trim())
        .filter(|p| !p.is_empty());
    if let Some(p) = custom {
        return Some(wraithgrid_core::paths::resolve_user_path(p, &home));
    }
    wraithgrid_core::platform::find_on_path(
        cli.spec().bin,
        |k| env.get(k).cloned(),
        wraithgrid_core::pane_env::Os::current(),
    )
}

/// Runs `f` with the MCP manager's view of the app: accounts, CLIs, each account's env.
fn with_deps<R>(config: &Config, f: impl FnOnce(&McpDeps<'_>) -> R) -> R {
    let base = crate::runtime::spawn_env();
    let clis = Clis(
        MCP_CLIS
            .iter()
            .map(|c| (*c, cli_binary(config, &base, c).map(ClaudeCli::new)))
            .collect(),
    );
    let accounts = crate::mods_glue::accounts(config);
    let env_for = |a: &wraithgrid_mods::Account| crate::mods_glue::env_for(config, &base, a);
    let log = |m: &str| eprintln!("[wraithgrid] mcp: {m}");
    f(&McpDeps {
        accounts: &accounts,
        run: &clis,
        env_for: &env_for,
        log: &log,
        list_timeout: Duration::from_secs(
            wraithgrid_core::prefs::number(&config.settings.prefs, "mcpTimeout").unsigned_abs(),
        ),
    })
}

fn is_mcp_cli(cli: AgentCli) -> bool {
    MCP_CLIS.contains(&cli.as_str())
}

/// One server and every account that has it (same name, transport and target).
#[derive(Clone, Debug, PartialEq)]
struct McpRow {
    key: String,
    server: McpServer,
    /// The accounts with this server, each with what its own CLI said about it.
    on: Vec<(String, McpServer)>,
}

/// Every account's list as one row per server, by name (`mergeServers`).
fn merge_servers(results: &[AccountServers]) -> Vec<McpRow> {
    let mut rows: Vec<McpRow> = vec![];
    for r in results {
        let Ok(servers) = &r.servers else { continue };
        for s in servers {
            let key = format!("{}\n{}\n{}", s.name, s.transport, s.target);
            let at = match rows.iter().position(|x| x.key == key) {
                Some(i) => i,
                None => {
                    rows.push(McpRow {
                        key,
                        server: s.clone(),
                        on: vec![],
                    });
                    rows.len() - 1
                }
            };
            let row = &mut rows[at];
            row.on.push((r.account_id.clone(), s.clone()));
            // claude's list names no env vars or headers; another CLI's may.
            for k in &s.env_keys {
                if !row.server.env_keys.contains(k) {
                    row.server.env_keys.push(k.clone());
                }
            }
            for k in &s.header_keys {
                if !row.server.header_keys.contains(k) {
                    row.server.header_keys.push(k.clone());
                }
            }
        }
    }
    rows.sort_by(|a, b| {
        a.server
            .name
            .to_lowercase()
            .cmp(&b.server.name.to_lowercase())
    });
    rows
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tone {
    Plain,
    Ok,
    Warn,
    Err,
}

/// A status as the screen says it, with its tone (`statusText`).
fn status_text(s: &McpServer) -> (&'static str, Tone) {
    match s.status.as_deref() {
        Some("connected") => (t!("connected"), Tone::Ok),
        Some("failed") => (t!("failed"), Tone::Err),
        Some("needs-auth") => (t!("needs sign-in"), Tone::Warn),
        Some("pending") => (t!("waiting for approval"), Tone::Warn),
        Some("disabled") => (t!("off"), Tone::Plain),
        _ => (
            match s.enabled {
                Some(false) => t!("off"),
                Some(true) => t!("on"),
                None => t!("added"),
            },
            Tone::Plain,
        ),
    }
}

/// Names of the env vars and headers a server sets; their values are never here.
fn keys_line(s: &McpServer) -> Option<String> {
    let parts: Vec<String> = [
        (!s.env_keys.is_empty()).then(|| format!("env {}", s.env_keys.join(", "))),
        (!s.header_keys.is_empty()).then(|| format!("headers {}", s.header_keys.join(", "))),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// What an add for several accounts came to, as one line; None when all took it.
fn add_error(res: &Result<Vec<FailedAccount>, String>) -> Option<String> {
    match res {
        Err(e) => Some(e.clone()),
        Ok(failed) => {
            let lines: Vec<String> = failed
                .iter()
                .map(|f| format!("{}: {}", f.account, f.error))
                .collect();
            (!lines.is_empty()).then(|| lines.join("\n"))
        }
    }
}

/// agy accounts share one config: one remove (or switch) covers them all.
fn once(ids: Vec<String>, accounts: &[Account]) -> Vec<String> {
    let mut agy = false;
    ids.into_iter()
        .filter(|id| {
            let is_agy = accounts
                .iter()
                .any(|a| &a.id == id && a.cli == AgentCli::Agy);
            if !is_agy {
                return true;
            }
            !std::mem::replace(&mut agy, true)
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transport {
    Stdio,
    Http,
    Sse,
}

impl Transport {
    fn as_str(self) -> &'static str {
        match self {
            Transport::Stdio => "stdio",
            Transport::Http => "http",
            Transport::Sse => "sse",
        }
    }
}

/// The Add dialog's fields as typed (`McpForm`), the values of pairs in masked fields.
struct AddForm {
    name: Entity<InputState>,
    transport: Transport,
    command: Entity<InputState>,
    args: Entity<TextareaState>,
    url: Entity<InputState>,
    env: Vec<(Entity<InputState>, Entity<InputState>)>,
    headers: Vec<(Entity<InputState>, Entity<InputState>)>,
    picked: Vec<String>,
    busy: bool,
    error: Option<String>,
}

/// What the form turns into for the manager (`formToServer`): blank pairs dropped, only the
/// transport's own fields kept.
fn form_json(
    name: &str,
    transport: Transport,
    command: &str,
    args: &str,
    url: &str,
    env: &[(String, String)],
    headers: &[(String, String)],
) -> Value {
    let pairs = |list: &[(String, String)]| -> Vec<Value> {
        list.iter()
            .map(|(k, v)| (k.trim().to_string(), v.clone()))
            .filter(|(k, v)| !k.is_empty() || !v.is_empty())
            .map(|(k, v)| json!({ "key": k, "value": v }))
            .collect()
    };
    let stdio = transport == Transport::Stdio;
    json!({
        "name": name.trim(),
        "transport": transport.as_str(),
        "command": if stdio { command.trim() } else { "" },
        "args": if stdio {
            args.split('\n').filter(|a| !a.trim().is_empty()).map(String::from).collect::<Vec<_>>()
        } else {
            vec![]
        },
        "url": if stdio { "" } else { url.trim() },
        "env": if stdio { pairs(env) } else { vec![] },
        "headers": if stdio { vec![] } else { pairs(headers) },
    })
}

pub struct McpView {
    focus: FocusHandle,
    config: Config,
    manager: Arc<McpManager>,
    results: Option<Vec<AccountServers>>,
    loading: bool,
    /// Per row key: working, what its last action came to, and which remove asks to confirm
    /// (`*`: every account's; else an account id).
    busy: Option<String>,
    errors: HashMap<String, String>,
    confirm: Option<(String, String)>,
    adding: Option<AddForm>,
    _subscriptions: Vec<Subscription>,
}

impl McpView {
    pub fn new(config: Config, cx: &mut Context<Self>) -> Self {
        let mut view = McpView {
            focus: cx.focus_handle(),
            config,
            manager: Arc::new(McpManager::new(wraithgrid_core::paths::home_dir())),
            results: None,
            loading: false,
            busy: None,
            errors: HashMap::new(),
            confirm: None,
            adding: None,
            _subscriptions: vec![],
        };
        view.load(cx);
        view
    }

    pub fn set_config(&mut self, config: Config, cx: &mut Context<Self>) {
        self.config = config;
        cx.notify();
    }

    fn accounts(&self) -> Vec<Account> {
        self.config
            .accounts
            .iter()
            .filter(|a| is_mcp_cli(a.cli))
            .cloned()
            .collect()
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        let (config, manager) = (self.config.clone(), self.manager.clone());
        let task = cx.background_spawn(async move { with_deps(&config, |d| manager.list(d)) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.results = Some(res);
                this.loading = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Removes the server from `ids` (or switches it), one account after another, then lists
    /// again; what failed shows under the row.
    fn run(
        &mut self,
        key: String,
        name: String,
        ids: Vec<String>,
        enabled: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(key.clone());
        self.confirm = None;
        let accounts = self.config.accounts.clone();
        let ids = once(ids, &accounts);
        let (config, manager) = (self.config.clone(), self.manager.clone());
        let task = cx.background_spawn(async move {
            with_deps(&config, |d| {
                let mut errors = vec![];
                for id in &ids {
                    let r = match enabled {
                        Some(on) => manager.set_enabled(d, id, &name, on),
                        None => manager.remove(d, id, &name),
                    };
                    if let Err(e) = r {
                        let who = accounts
                            .iter()
                            .find(|a| &a.id == id)
                            .map_or(id.clone(), |a| a.name.clone());
                        errors.push(format!("{who}: {e}"));
                    }
                }
                (errors, manager.list(d))
            })
        });
        cx.spawn(async move |this, cx| {
            let (errors, list) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.results = Some(list);
                if errors.is_empty() {
                    this.errors.remove(&key);
                } else {
                    this.errors.insert(key, errors.join("\n"));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = |p: &str, window: &mut Window, cx: &mut Context<Self>| {
            let p = p.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(p))
        };
        let name = input("github", window, cx);
        let command = input("npx", window, cx);
        let url = input("https://mcp.example.com/mcp", window, cx);
        let args = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("-y\n@modelcontextprotocol/server-filesystem\n~/work")
                .auto_grow(3, 8)
        });
        for i in [&name, &command, &url] {
            self._subscriptions
                .push(cx.subscribe(i, |this, _, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change) {
                        if let Some(f) = &mut this.adding {
                            f.error = None;
                        }
                        cx.notify();
                    }
                }));
        }
        let all = wraithgrid_core::prefs::text(&self.config.settings.prefs, "mcpAddTo") == "all";
        let picked = if all {
            self.accounts().into_iter().map(|a| a.id).collect()
        } else {
            vec![]
        };
        window.focus(&name.focus_handle(cx), cx);
        self.adding = Some(AddForm {
            name,
            transport: Transport::Stdio,
            command,
            args,
            url,
            env: vec![],
            headers: vec![],
            picked,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    fn add_pair(&mut self, header: bool, window: &mut Window, cx: &mut Context<Self>) {
        let key = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if header {
                t!("Authorization")
            } else {
                "API_KEY"
            })
        });
        let value = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("Value"))
                .masked(true)
        });
        if let Some(f) = &mut self.adding {
            if header {
                f.headers.push((key, value));
            } else {
                f.env.push((key, value));
            }
        }
        cx.notify();
    }

    /// The form as the manager takes it, or why it can't be sent.
    fn form_server(&self, cx: &App) -> Option<Result<NewServer, String>> {
        let f = self.adding.as_ref()?;
        let v = |i: &Entity<InputState>| i.read(cx).value().to_string();
        let pairs = |list: &[(Entity<InputState>, Entity<InputState>)]| -> Vec<(String, String)> {
            list.iter().map(|(k, val)| (v(k), v(val))).collect()
        };
        let json = form_json(
            &v(&f.name),
            f.transport,
            &v(&f.command),
            &f.args.read(cx).value(),
            &v(&f.url),
            &pairs(&f.env),
            &pairs(&f.headers),
        );
        Some(NewServer::from_json(&json))
    }

    /// Why an account can't take the server as typed, or None.
    fn why_not(&self, a: &Account, cx: &App) -> Option<String> {
        let f = self.adding.as_ref()?;
        // The transport and pairs decide; a server not valid yet is checked as its transport.
        let probe = NewServer {
            name: "x".into(),
            transport: f.transport.as_str().into(),
            command: String::new(),
            args: vec![],
            url: String::new(),
            env: vec![],
            headers: f
                .headers
                .iter()
                .map(|(k, v)| {
                    (
                        k.read(cx).value().to_string(),
                        v.read(cx).value().to_string(),
                    )
                })
                .filter(|(k, v)| !k.trim().is_empty() || !v.is_empty())
                .collect(),
        };
        check_support(a.cli.as_str(), &probe, "user").err()
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(server) = self.form_server(cx) else {
            return;
        };
        let able: Vec<String> = self
            .accounts()
            .iter()
            .filter(|a| self.why_not(a, cx).is_none())
            .map(|a| a.id.clone())
            .collect();
        let Some(f) = &mut self.adding else { return };
        let server = match server {
            Ok(s) => s,
            Err(e) => {
                f.error = Some(e);
                return cx.notify();
            }
        };
        let chosen: Vec<String> = f
            .picked
            .iter()
            .filter(|id| able.contains(id))
            .cloned()
            .collect();
        if chosen.is_empty() {
            f.error = Some(t!("Pick at least one account.").into());
            return cx.notify();
        }
        f.busy = true;
        let (config, manager) = (self.config.clone(), self.manager.clone());
        let n = chosen.len();
        let task = cx.background_spawn(async move {
            with_deps(&config, |d| {
                let res = manager.add(d, &server, &chosen);
                let took = matches!(&res, Ok(failed) if failed.len() < n);
                (add_error(&res), took.then(|| manager.list(d)))
            })
        });
        cx.spawn(async move |this, cx| {
            let (err, list) = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(list) = list {
                    this.results = Some(list);
                }
                match err {
                    Some(e) => {
                        if let Some(f) = &mut this.adding {
                            f.busy = false;
                            f.error = Some(e);
                        }
                    }
                    None => this.adding = None,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Focusable for McpView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A small tag after a server's name (`.cli-tag`: 11px `--fa`, the UI font, no chip).
fn tag(text: String, cx: &App) -> Div {
    div()
        .flex_none()
        .text_size(z(12.))
        .text_color(fa(cx))
        .child(text)
}

impl McpView {
    fn server_row(
        &self,
        row: &McpRow,
        first: bool,
        accounts: &[Account],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let s = &row.server;
        let key = row.key.clone();
        let busy = self.busy.as_ref() == Some(&key);
        let confirm = self
            .confirm
            .as_ref()
            .filter(|(k, _)| *k == key)
            .map(|(_, w)| w.clone());
        let removable: Vec<String> = row
            .on
            .iter()
            .filter(|(_, o)| o.removable)
            .map(|(id, _)| id.clone())
            .collect();
        let toggleable: Vec<String> = row
            .on
            .iter()
            .filter(|(_, o)| o.toggleable)
            .map(|(id, _)| id.clone())
            .collect();
        let all_on = row.on.iter().all(|(_, o)| o.enabled != Some(false));
        let tone = |t: Tone| match t {
            // `.mcp-st`: `--fa` unless it has a tone.
            Tone::Plain => fa(cx),
            Tone::Ok => theme.success,
            Tone::Warn => theme.warning,
            Tone::Err => theme.danger,
        };
        let many = row.on.len() > 1;
        let chips = row.on.iter().filter_map(|(id, o)| {
            let a = accounts.iter().find(|a| &a.id == id)?;
            let (text, t) = status_text(o);
            let ck = format!("{}|{}", s.name, a.id);
            let asking = confirm.as_deref() == Some(ck.as_str());
            let (k1, k2, n1, aid, aid2) = (
                key.clone(),
                key.clone(),
                s.name.clone(),
                a.id.clone(),
                a.id.clone(),
            );
            let ck2 = ck.clone();
            Some(
                // `.mcp-acct`: plain words on the line, no chip.
                div()
                    .flex()
                    .items_center()
                    .gap(z(4.))
                    .min_h(z(24.))
                    .text_size(z(12.))
                    .child(provider_logo(a.cli.as_str(), &a.name, 12., cx))
                    .child(a.name.clone())
                    .child(
                        div()
                            .id(SharedString::from(format!("mcp-st-{ck}")))
                            .ml(z(2.))
                            .text_size(z(12.))
                            .text_color(tone(t))
                            .child(text)
                            .when_some(o.detail.clone(), |d, detail| {
                                d.tooltip(move |window, cx| {
                                    crate::tooltip::tip(detail.clone()).build(window, cx)
                                })
                            }),
                    )
                    .when(many && o.removable, |d| {
                        if asking {
                            d.child(
                                button(
                                    SharedString::from(format!("mcp-rm1-ok-{ck}")),
                                    t!("Remove"),
                                    None,
                                    Btn::Danger,
                                    true,
                                    !busy,
                                    cx,
                                )
                                .h(z(22.))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.run(
                                            k1.clone(),
                                            n1.clone(),
                                            vec![aid.clone()],
                                            None,
                                            cx,
                                        )
                                    },
                                )),
                            )
                        } else {
                            d.child(
                                icon_button(
                                    SharedString::from(format!("mcp-rm1-{ck}")),
                                    "Close",
                                    t!("Remove {name} from {name2}", name = s.name, name2 = a.name),
                                    22.,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        let _ = &aid2;
                                        this.confirm = Some((k2.clone(), ck2.clone()));
                                        cx.notify();
                                    },
                                )),
                            )
                        }
                    })
                    .into_any_element(),
            )
        });
        let has_agy = row.on.iter().any(|(id, _)| {
            accounts
                .iter()
                .any(|a| &a.id == id && a.cli == AgentCli::Agy)
        });
        let all_ask = confirm.as_deref() == Some("*");
        let rm_label = if busy {
            t!("Working…").to_string()
        } else if all_ask {
            if removable.len() > 1 {
                t!(
                    "Remove from {removable} accounts",
                    removable = removable.len()
                )
            } else {
                t!("Click to remove").to_string()
            }
        } else {
            t!("Remove").to_string()
        };
        let (k_rm, n_rm, k_sw, n_sw) = (key.clone(), s.name.clone(), key.clone(), s.name.clone());
        div()
            .id(SharedString::from(format!("mcp-row-{}", s.name)))
            .role(Role::ListItem)
            .aria_label(s.name.clone())
            // `.mod-row`: 9px, a hairline between rows (none above the first).
            .py(z(9.))
            .when(first, |d| d.pt_0())
            .flex()
            .items_start()
            .gap(z(12.))
            .when(!first, |d| d.border_t_1().border_color(hair(cx)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(z(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(z(6.))
                            .child(
                                div()
                                    .text_size(z(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(s.name.clone()),
                            )
                            .child(tag(s.transport.clone(), cx))
                            .when(s.scope != "user", |d| d.child(tag(s.scope.clone(), cx))),
                    )
                    .child(
                        div()
                            .font_family(crate::terminal::mono(cx))
                            .text_size(z(12.))
                            .text_color(mu(cx))
                            .truncate()
                            .child(s.target.clone()),
                    )
                    .when_some(keys_line(s), |d, k| {
                        d.child(ui::hint(k, cx).text_size(z(12.)))
                    })
                    .child(
                        div()
                            .mt(z(4.))
                            .flex()
                            .flex_wrap()
                            .gap(z(6.))
                            .children(chips),
                    )
                    .when(has_agy, |d| {
                        d.child(
                            ui::hint(
                                t!("agy keeps one list for every agy account on this computer."),
                                cx,
                            )
                            .text_size(z(12.)),
                        )
                    })
                    .when_some(self.errors.get(&key).cloned(), |d, e| {
                        d.child(ui::err_line(
                            SharedString::from(format!("mcp-err-{}", s.name)),
                            e,
                            cx,
                        ))
                    }),
            )
            .when(!removable.is_empty(), |d| {
                d.child(
                    button(
                        SharedString::from(format!("mcp-rm-{}", s.name)),
                        rm_label,
                        None,
                        if all_ask { Btn::Danger } else { Btn::Ghost },
                        true,
                        self.busy.is_none(),
                        cx,
                    )
                    .when(self.busy.is_none(), |b| {
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            let asking = this
                                .confirm
                                .as_ref()
                                .is_some_and(|(k, w)| *k == k_rm && w == "*");
                            if asking {
                                this.run(k_rm.clone(), n_rm.clone(), removable.clone(), None, cx)
                            } else {
                                this.confirm = Some((k_rm.clone(), "*".into()));
                                cx.notify();
                            }
                        }))
                    }),
                )
            })
            .when(!toggleable.is_empty(), |d| {
                d.child(
                    div().pt(z(4.)).child(
                        Switch::new(SharedString::from(format!("mcp-sw-{}", s.name)))
                            .color(crate::theme::accent(cx))
                            .checked(all_on)
                            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                // One action at a time.
                                if this.busy.is_none() {
                                    this.run(
                                        k_sw.clone(),
                                        n_sw.clone(),
                                        toggleable.clone(),
                                        Some(*v),
                                        cx,
                                    )
                                }
                            })),
                    ),
                )
            })
            .into_any_element()
    }

    fn pair_rows(&self, header: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(f) = &self.adding else {
            return div().into_any_element();
        };
        let list = if header { &f.headers } else { &f.env };
        let what = if header {
            t!("Header")
        } else {
            t!("Environment variable")
        };
        let rows = list.iter().enumerate().map(|(i, (k, v))| {
            div()
                .flex()
                .items_center()
                .gap(z(6.))
                .child(div().flex_1().child(field(k, None, 34., cx)))
                .child(div().flex_1().child(field(v, None, 34., cx)))
                .child(
                    icon_button(
                        SharedString::from(format!("mcp-pair-rm-{header}-{i}")),
                        "Close",
                        t!("Remove {what} {i}", what = what.to_lowercase(), i = i + 1),
                        28.,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(f) = &mut this.adding {
                            let list = if header { &mut f.headers } else { &mut f.env };
                            if i < list.len() {
                                list.remove(i);
                            }
                        }
                        cx.notify();
                    })),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(z(6.))
            .child(ui::label(format!("{what}s"), cx))
            .children(rows)
            .child(
                div().flex().child(
                    button(
                        SharedString::from(format!("mcp-pair-add-{header}")),
                        t!("Add {what}", what = what.to_lowercase()),
                        Some("Plus"),
                        Btn::Ghost,
                        true,
                        true,
                        cx,
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.add_pair(header, window, cx)),
                    ),
                ),
            )
            .into_any_element()
    }

    fn add_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.adding.as_ref()?;
        let theme = cx.theme().clone();
        let accounts = self.accounts();
        let transport = f.transport;
        let seg = ui::seg_track(cx).children(
            [
                (Transport::Stdio, t!("Command (stdio)")),
                (Transport::Http, "HTTP"),
                (Transport::Sse, "SSE"),
            ]
            .into_iter()
            .map(|(t, label)| {
                ui::seg_item(
                    SharedString::from(format!("mcp-tr-{}", t.as_str())),
                    label,
                    t == transport,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(f) = &mut this.adding {
                        f.transport = t;
                        f.error = None;
                    }
                    cx.notify();
                }))
            }),
        );
        let lbl = |t: &'static str, cx: &App| ui::label(t, cx);
        let fields = if transport == Transport::Stdio {
            div()
                .flex()
                .flex_col()
                .gap(z(18.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(z(6.))
                        .child(lbl(t!("Command"), cx))
                        .child(
                            field(&f.command, None, 36., cx).font_family(crate::terminal::mono(cx)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(z(6.))
                        .child(
                            div()
                                .flex()
                                .gap(z(4.))
                                .child(lbl(t!("Arguments"), cx))
                                .child(
                                    div()
                                        .text_size(z(13.))
                                        .text_color(fa(cx))
                                        .child(t!("(one per line)")),
                                ),
                        )
                        .child(
                            div()
                                .rounded(crate::tokens::r2())
                                .bg(ui::fill(cx))
                                .px(z(4.))
                                .font_family(crate::terminal::mono(cx))
                                .text_size(z(13.))
                                .child(Textarea::new(&f.args).appearance(false)),
                        ),
                )
                .child(self.pair_rows(false, cx))
        } else {
            div()
                .flex()
                .flex_col()
                .gap(z(18.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(z(6.))
                        .child(lbl("URL", cx))
                        .child(field(&f.url, None, 36., cx).font_family(crate::terminal::mono(cx))),
                )
                .child(self.pair_rows(true, cx))
        };
        let able: Vec<String> = accounts
            .iter()
            .filter(|a| self.why_not(a, cx).is_none())
            .map(|a| a.id.clone())
            .collect();
        let chosen: Vec<&String> = f.picked.iter().filter(|id| able.contains(id)).collect();
        let all = !able.is_empty() && chosen.len() == able.len();
        let check = |on: bool, cx: &App| {
            div()
                .size(z(15.))
                .flex_none()
                .rounded(crate::tokens::r1())
                .border_1()
                .border_color(if on {
                    theme.foreground
                } else {
                    theme.foreground.opacity(0.32)
                })
                .when(on, |d| d.bg(theme.foreground))
                .flex()
                .items_center()
                .justify_center()
                .when(on, |d| d.child(ic("Check", 11., theme.background)))
                .text_color(mu(cx))
        };
        let all_able = able.clone();
        let mut picks: Vec<AnyElement> = vec![div()
            .id("mcp-pick-all")
            .role(Role::CheckBox)
            .aria_label(t!("All accounts"))
            .aria_toggled(if all { Toggled::True } else { Toggled::False })
            .flex()
            .items_center()
            .gap(z(8.))
            .cursor_pointer()
            .child(check(all, cx))
            .child(t!("All accounts"))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(f) = &mut this.adding {
                    f.picked = if all { vec![] } else { all_able.clone() };
                    f.error = None;
                }
                cx.notify();
            }))
            .into_any_element()];
        for a in &accounts {
            let no = self.why_not(a, cx);
            let on = no.is_none() && chosen.contains(&&a.id);
            let id = a.id.clone();
            let enabled = no.is_none();
            picks.push(
                div()
                    .id(SharedString::from(format!("mcp-pick-{}", a.id)))
                    .role(Role::CheckBox)
                    .aria_label(a.name.clone())
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .when(!enabled, |d| d.opacity(0.5))
                    .child(check(on, cx))
                    .child(provider_logo(a.cli.as_str(), &a.name, 13., cx))
                    .child(a.name.clone())
                    .child(
                        div()
                            .text_size(z(13.))
                            .text_color(fa(cx))
                            .child(no.unwrap_or_else(|| a.cli.spec().label.to_string())),
                    )
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(f) = &mut this.adding {
                                    if let Some(i) = f.picked.iter().position(|x| *x == id) {
                                        f.picked.remove(i);
                                    } else {
                                        f.picked.push(id.clone());
                                    }
                                    f.error = None;
                                }
                                cx.notify();
                            }))
                    })
                    .into_any_element(),
            );
        }
        let accounts_part = div()
            .flex()
            .flex_col()
            .gap(z(8.))
            .child(lbl(t!("Accounts"), cx))
            .map(|d| {
                if accounts.is_empty() {
                    d.child(ui::hint(t!("No claude, codex or agy account yet."), cx))
                } else {
                    d.children(picks).child(
                        ui::hint(
                            t!("Added at user scope, through each account's own mcp add."),
                            cx,
                        )
                        .text_size(z(12.)),
                    )
                }
            });
        let body = dialog_body()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(6.))
                    .child(lbl(t!("Name"), cx))
                    .child(field(&f.name, None, 36., cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(6.))
                    .child(lbl(t!("Transport"), cx))
                    .child(seg),
            )
            .child(fields)
            .child(accounts_part);
        let busy = f.busy;
        let foot = dialog_foot()
            .border_t_1()
            .border_color(hair(cx))
            .pt(z(12.))
            .pb(z(14.))
            .when_some(f.error.clone(), |d, e| {
                d.child(div().flex_1().child(ui::err_line("mcp-add-err", e, cx)))
            })
            .child(
                button(
                    "mcp-add-cancel",
                    t!("Cancel"),
                    None,
                    Btn::Ghost,
                    false,
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.adding = None;
                    cx.notify();
                })),
            )
            .child(
                button(
                    "mcp-add-ok",
                    if busy {
                        t!("Adding…")
                    } else {
                        t!("Add server")
                    },
                    None,
                    Btn::Solid,
                    false,
                    !busy,
                    cx,
                )
                .when(!busy, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                }),
            );
        Some(dialog_layer(
            "mcp-add",
            t!("Add MCP server"),
            600.,
            vec![
                dialog_head(None, t!("Add MCP server")).into_any_element(),
                body.into_any_element(),
                foot.into_any_element(),
            ],
            cx.listener(|this, _, _, cx| {
                this.adding = None;
                cx.notify();
            }),
            window,
            cx,
        ))
    }
}

impl Render for McpView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let accounts = self.accounts();
        let others: Vec<&'static str> = {
            let mut v: Vec<&'static str> = vec![];
            for a in &self.config.accounts {
                if !is_mcp_cli(a.cli) && !v.contains(&a.cli.spec().label) {
                    v.push(a.cli.spec().label);
                }
            }
            v
        };
        let loading = self.loading || self.results.is_none();
        let acts = vec![
            button(
                "mcp-refresh",
                if loading {
                    t!("Refreshing…")
                } else {
                    t!("Refresh")
                },
                Some("Restart"),
                Btn::Plain,
                false,
                !loading,
                cx,
            )
            .when(!loading, |b| {
                b.on_click(cx.listener(|this, _, _, cx| this.load(cx)))
            })
            .into_any_element(),
            button(
                "mcp-add",
                t!("Add server"),
                Some("Plus"),
                Btn::Solid,
                false,
                !accounts.is_empty(),
                cx,
            )
            .when(!accounts.is_empty(), |b| {
                b.on_click(cx.listener(|this, _, window, cx| this.open_add(window, cx)))
            })
            .into_any_element(),
        ];
        let head = ui::head(
            t!("MCP servers"),
            t!("Tools and data sources your agents can use. Each account's own CLI lists, adds and removes them, so nothing is copied out of its folder."),
            acts,
            cx,
        )
        .pb(z(18.));
        let title = match accounts.len() {
            0 => t!("No account yet").to_string(),
            1 => accounts[0].name.clone(),
            n => t!("All {n} accounts", n = n),
        };
        let mut servers = ui::srow(
            title,
            Some(
                t!("One list for every {mcp_clis} account, with what each CLI reports about the server. Running chats pick up a change when they restart.", mcp_clis = MCP_CLIS.join(", "))
                .into(),
            ),
            cx,
        );
        let results = self.results.clone();
        for r in results.iter().flatten() {
            if let (Err(e), Some(a)) = (&r.servers, accounts.iter().find(|a| a.id == r.account_id))
            {
                servers = servers.child(ui::err_line(
                    SharedString::from(format!("mcp-fail-{}", a.id)),
                    format!("{}: {e}", a.name),
                    cx,
                ));
            }
        }
        servers = match &results {
            _ if accounts.is_empty() => servers.child(ui::hint(
                t!("Add a claude, codex or agy account to manage its servers."),
                cx,
            )),
            None => servers.child(ui::hint(
                t!("Asking each CLI… (claude checks every server, which takes a moment)"),
                cx,
            )),
            Some(results) => {
                let rows = merge_servers(results);
                let failed = results.iter().filter(|r| r.servers.is_err()).count();
                if rows.is_empty() {
                    servers.when(failed < results.len(), |d| {
                        d.child(ui::hint(
                            t!("No MCP servers yet. Add one with Add server."),
                            cx,
                        ))
                    })
                } else {
                    let list: Vec<AnyElement> = rows
                        .iter()
                        .enumerate()
                        .map(|(i, row)| {
                            self.server_row(row, i == 0, &self.config.accounts.clone(), cx)
                        })
                        .collect();
                    servers.child(
                        div()
                            .id("mcp-list")
                            .aria_label(t!("MCP servers"))
                            .flex()
                            .flex_col()
                            .children(list),
                    )
                }
            }
        };
        let not_here = (!others.is_empty()).then(|| {
            ui::srow(t!("Not managed here yet"), None, cx).child(ui::hint(
                t!("{others}: Wraithgrid only changes MCP servers through a CLI's own mcp command, and these haven't been checked yet. Set their servers up in the CLI itself.", others = others.join(", ")),
                cx,
            ))
        });
        let dialog = self.add_dialog(window, cx);
        ui::page(
            "mcp",
            760.,
            div()
                .flex()
                .flex_col()
                .child(head)
                .child(ui::group(t!("Servers")))
                .child(servers)
                .children(not_here),
        )
        .track_focus(&self.focus)
        .text_color(cx.theme().foreground)
        .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
            if e.keystroke.key == "escape" && (this.adding.is_some() || this.confirm.is_some()) {
                cx.stop_propagation();
                if this.adding.take().is_none() {
                    this.confirm = None;
                }
                cx.notify();
            }
        }))
        .children(dialog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn server(name: &str, target: &str) -> McpServer {
        McpServer {
            name: name.into(),
            transport: "stdio".into(),
            target: target.into(),
            scope: "user".into(),
            enabled: None,
            status: Some("connected".into()),
            detail: None,
            env_keys: vec![],
            header_keys: vec![],
            removable: true,
            toggleable: false,
        }
    }

    #[test]
    fn servers_merge_by_name_transport_and_target() {
        let mut gh = server("github", "npx gh");
        gh.env_keys = vec!["TOKEN".into()];
        let results = vec![
            AccountServers {
                account_id: "a".into(),
                servers: Ok(vec![server("zed", "z"), server("github", "npx gh")]),
            },
            AccountServers {
                account_id: "b".into(),
                servers: Ok(vec![gh, server("github", "other")]),
            },
            AccountServers {
                account_id: "c".into(),
                servers: Err("no".into()),
            },
        ];
        let rows = merge_servers(&results);
        let names: Vec<(&str, usize)> = rows
            .iter()
            .map(|r| (r.server.name.as_str(), r.on.len()))
            .collect();
        assert_eq!(names, vec![("github", 2), ("github", 1), ("zed", 1)]);
        assert_eq!(rows[0].server.env_keys, vec!["TOKEN".to_string()]);
    }

    #[test]
    fn statuses_read_as_the_screen_says_them() {
        let mut s = server("x", "y");
        assert_eq!(status_text(&s), ("connected", Tone::Ok));
        s.status = Some("needs-auth".into());
        assert_eq!(status_text(&s).1, Tone::Warn);
        s.status = None;
        s.enabled = Some(false);
        assert_eq!(status_text(&s).0, "off");
        s.enabled = None;
        assert_eq!(status_text(&s).0, "added");
        s.header_keys = vec!["Auth".into()];
        s.env_keys = vec!["K".into()];
        assert_eq!(keys_line(&s).as_deref(), Some("env K · headers Auth"));
    }

    #[test]
    fn form_keeps_only_the_transports_fields() {
        let env = vec![
            ("KEY".to_string(), "v".to_string()),
            (" ".into(), String::new()),
        ];
        let v = form_json(
            " gh ",
            Transport::Stdio,
            "npx",
            "-y\n\npkg\n",
            "",
            &env,
            &[],
        );
        let s = NewServer::from_json(&v).unwrap();
        assert_eq!(s.name, "gh");
        assert_eq!(s.args, vec!["-y", "pkg"]);
        assert_eq!(s.env, vec![("KEY".to_string(), "v".to_string())]);
        let v = form_json(
            "h",
            Transport::Http,
            "npx",
            "a",
            "https://x.dev/mcp",
            &env,
            &[],
        );
        let s = NewServer::from_json(&v).unwrap();
        assert!(s.command.is_empty() && s.env.is_empty());
        assert_eq!(s.url, "https://x.dev/mcp");
        assert!(
            NewServer::from_json(&form_json("", Transport::Stdio, "", "", "", &[], &[])).is_err()
        );
    }

    #[test]
    fn agy_accounts_are_asked_once() {
        let acc = |id: &str, cli| Account {
            id: id.into(),
            name: id.into(),
            cli,
            config_dir: String::new(),
            color: String::new(),
            signed_in: true,
            imported: false,
            icon: String::new(),
            folder_id: None,
            extra: wraithgrid_core::config::Extra::new(),
        };
        let accounts = vec![
            acc("a", AgentCli::Agy),
            acc("b", AgentCli::Agy),
            acc("c", AgentCli::Claude),
        ];
        let ids = vec!["a".to_string(), "b".into(), "c".into()];
        assert_eq!(once(ids, &accounts), vec!["a", "c"]);
        let failed = Ok(vec![FailedAccount {
            account: "w".into(),
            error: "e".into(),
        }]);
        assert_eq!(add_error(&failed).as_deref(), Some("w: e"));
        assert_eq!(add_error(&Ok(vec![])), None);
    }
}

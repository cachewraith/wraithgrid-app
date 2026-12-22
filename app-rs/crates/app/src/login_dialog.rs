//! Sign in without a terminal (`LoginDialog.tsx` + `Logins` in login.ts): the CLI's own login
//! runs over pipes in the account's folder; this shows its link, takes the code the page may
//! show (claude) or shows the one-time code to type there (codex), and says who is signed in
//! at the end. Tokens never pass through Wraithgrid. Add account embeds the same body in its
//! own dialog (`LoginBody` in 2.16), so who signed in (email, plan) is reported with the event.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

use futures::StreamExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;
use crate::dialogs::{hold_backdrop, ModalFocus};
use crate::page::{z, Btn};
use wraithgrid_core::agent_cli::AgentCli;
use wraithgrid_core::config::{Account, Config};
use wraithgrid_core::login::{last_line, login_service, login_url, AuthStatus, LoginFlow};
use wraithgrid_core::pane_env::Os;

const OUTPUT_MAX: usize = 64_000;

/// The running login and its stdin (claude reads the pasted code there).
type Running = Arc<Mutex<Option<(Child, Option<ChildStdin>)>>>;

pub enum LoginEvent {
    /// The status command says it worked, and as whom (what the CLI reports; nothing is read
    /// from the account's folder).
    SignedIn(AuthStatus),
    UseTerminal,
    /// Cancel / Done, or Back when embedded: leave the sign-in.
    Close,
}

/// How to run one account's sign-in: its CLI, the binary, its pane environment and where.
pub struct LoginSpawn {
    pub cli: AgentCli,
    pub flow: LoginFlow,
    pub program: PathBuf,
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
}

/// The sign-in for `account`, when its CLI signs in over pipes and its binary is found
/// (`settings.cliPaths`, else PATH; claude as the mods pick it). None: sign in in a terminal.
pub fn login_spawn(config: &Config, account: &Account) -> Option<LoginSpawn> {
    let flow = wraithgrid_core::login::login_flow(account.cli)?;
    let env = crate::runtime::spawn_env();
    let home = wraithgrid_core::paths::home_dir();
    let program = if account.cli == AgentCli::Claude {
        crate::mods_glue::claude_binary(config, &env)
    } else {
        config
            .settings
            .cli_paths
            .iter()
            .find(|(cli, p)| *cli == account.cli && !p.trim().is_empty())
            .map(|(_, p)| wraithgrid_core::paths::resolve_user_path(p.trim(), &home))
            .or_else(|| {
                wraithgrid_core::platform::find_on_path(
                    account.cli.spec().bin,
                    |k| env.get(k).cloned(),
                    Os::current(),
                )
            })
    }?;
    let env = wraithgrid_core::pane_env::build_pane_env(wraithgrid_core::pane_env::PaneEnvInput {
        base: &env,
        shell: false,
        cli: account.cli,
        config_dir: Some(account.config_dir.as_str()),
        home: &home,
        mod_dirs: &config.settings.mod_dirs,
        os: Os::current(),
    });
    Some(LoginSpawn {
        cli: account.cli,
        flow,
        program,
        env,
        cwd: home,
    })
}

enum Step {
    Starting,
    Url {
        url: String,
        sent: bool,
        device_code: Option<String>,
    },
    Done(AuthStatus),
    Error(String),
}

/// What the login process says, from its reader threads.
enum Out {
    Chunk(String),
    Exit(Option<String>),
}

pub struct LoginDialog {
    flow: LoginFlow,
    program: PathBuf,
    env: BTreeMap<String, String>,
    cwd: PathBuf,
    name: String,
    service: &'static str,
    /// Drawn inside Add account: the body and its buttons, no frame or title.
    embedded: bool,
    step: Step,
    out: String,
    code: Entity<InputState>,
    child: Running,
    focus: ModalFocus,
    /// The code field was focused once its step showed.
    code_focused: bool,
    _rx: Option<Task<()>>,
}

impl LoginDialog {
    /// Starts the sign-in at once; `embedded` draws it inside Add account.
    pub fn new(
        spawn: LoginSpawn,
        name: String,
        embedded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let LoginSpawn {
            cli,
            flow,
            program,
            env,
            cwd,
        } = spawn;
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("Code"));
        cx.subscribe(&code, |this, _, e: &InputEvent, cx| match e {
            InputEvent::PressEnter { .. } => this.submit(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        let mut dialog = LoginDialog {
            flow,
            program,
            env,
            cwd,
            name,
            service: login_service(cli),
            embedded,
            step: Step::Starting,
            out: String::new(),
            code,
            child: Arc::new(Mutex::new(None)),
            focus: ModalFocus::new(),
            code_focused: false,
            _rx: None,
        };
        dialog.start(cx);
        dialog
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = wraithgrid_process::background(&self.program);
        cmd.args(args)
            .current_dir(&self.cwd)
            .env_clear()
            .envs(&self.env);
        cmd
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.cancel();
        self.step = Step::Starting;
        self.out.clear();
        self.code_focused = false;
        self.code.update(cx, |i, cx| i.set_disabled(false, cx));
        let mut cmd = self.command(self.flow.login);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Out>();
        match cmd.spawn() {
            Ok(mut child) => {
                let mut readers = Vec::new();
                for pipe in [
                    child
                        .stdout
                        .take()
                        .map(|p| Box::new(p) as Box<dyn Read + Send>),
                    child
                        .stderr
                        .take()
                        .map(|p| Box::new(p) as Box<dyn Read + Send>),
                ]
                .into_iter()
                .flatten()
                {
                    let tx = tx.clone();
                    readers.push(std::thread::spawn(move || {
                        let mut pipe = pipe;
                        let mut buf = [0u8; 4096];
                        while let Ok(n) = pipe.read(&mut buf) {
                            if n == 0 {
                                break;
                            }
                            let chunk = String::from_utf8_lossy(&buf[..n]).into_owned();
                            if tx.unbounded_send(Out::Chunk(chunk)).is_err() {
                                break;
                            }
                        }
                    }));
                }
                let stdin = child.stdin.take();
                *self.child.lock().unwrap() = Some((child, stdin));
                let (waiter, tx) = (self.child.clone(), tx);
                std::thread::spawn(move || loop {
                    let done = {
                        let mut g = waiter.lock().unwrap();
                        match g.as_mut().map(|(c, _)| c.try_wait()) {
                            Some(Ok(Some(_))) | Some(Err(_)) | None => true,
                            Some(Ok(None)) => false,
                        }
                    };
                    if done {
                        // The last lines may still be in the pipes: Exit goes after them, so
                        // `finish` reads the whole output. A helper the CLI left running can
                        // hold a pipe open, so this waits 2 s at most.
                        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
                        while readers.iter().any(|r| !r.is_finished())
                            && std::time::Instant::now() < until
                        {
                            std::thread::sleep(std::time::Duration::from_millis(20));
                        }
                        let _ = tx.unbounded_send(Out::Exit(None));
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(200));
                });
            }
            Err(e) => {
                let _ = tx.unbounded_send(Out::Exit(Some(format!(
                    "Could not run {}: {e}",
                    self.program.display()
                ))));
            }
        }
        self._rx = Some(cx.spawn(async move |this, cx| {
            while let Some(o) = rx.next().await {
                let stop = matches!(o, Out::Exit(_));
                if this.update(cx, |this, cx| this.output(o, cx)).is_err() || stop {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn output(&mut self, o: Out, cx: &mut Context<Self>) {
        match o {
            Out::Chunk(text) => {
                if self.out.len() < OUTPUT_MAX {
                    self.out.push_str(&text);
                }
                if matches!(self.step, Step::Starting) {
                    let url = login_url(&self.out, self.flow.hosts);
                    // A device sign-in shows its code after the link: wait for both.
                    let code = self.flow.device_code(&self.out);
                    if let (Some(url), true) = (url, code.is_some() || !self.flow.device) {
                        self.step = Step::Url {
                            url,
                            sent: false,
                            device_code: code,
                        };
                    }
                }
            }
            Out::Exit(error) => self.finish(error, cx),
        }
        cx.notify();
    }

    /// The login ended: the status command says whether it worked.
    fn finish(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        *self.child.lock().unwrap() = None;
        let mut cmd = self.command(self.flow.status);
        let (stderr, last) = (self.flow.status_stderr, last_line(&self.out));
        cx.spawn(async move |this, cx| {
            let text = cx
                .background_spawn(async move {
                    cmd.output()
                        .map(|o| {
                            let mut t = String::from_utf8_lossy(&o.stdout).into_owned();
                            if stderr {
                                t.push_str(&String::from_utf8_lossy(&o.stderr));
                            }
                            t
                        })
                        .unwrap_or_default()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let s = this.flow.parse_status(&text);
                if s.logged_in {
                    this.step = Step::Done(s.clone());
                    cx.emit(LoginEvent::SignedIn(s));
                } else {
                    this.step = Step::Error(error.unwrap_or_else(|| {
                        if last.is_empty() {
                            "Sign-in did not finish.".into()
                        } else {
                            last
                        }
                    }));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The code the sign-in page showed, typed into claude's prompt.
    fn submit(&mut self, cx: &mut Context<Self>) {
        let code = self.code.read(cx).value().trim().to_string();
        let ok = !code.is_empty()
            && code.len() <= 2048
            && code.bytes().all(|b| (0x21..=0x7e).contains(&b));
        let Step::Url {
            sent,
            device_code: None,
            ..
        } = &mut self.step
        else {
            return;
        };
        if !ok || *sent {
            return;
        }
        if let Some((_, Some(stdin))) = self.child.lock().unwrap().as_mut() {
            let _ = stdin.write_all(format!("{code}\n").as_bytes());
            let _ = stdin.flush();
        }
        *sent = true;
        // Sent once: claude reads one code per sign-in.
        self.code.update(cx, |i, cx| i.set_disabled(true, cx));
        cx.notify();
    }

    /// "Try again": a fresh sign-in, with the code field cleared.
    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.code.update(cx, |i, cx| i.set_value("", window, cx));
        self.start(cx);
    }

    /// Ends a login still running.
    pub(crate) fn cancel(&mut self) {
        if let Some((mut child, _)) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for LoginDialog {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl EventEmitter<LoginEvent> for LoginDialog {}

impl Render for LoginDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Before the code field takes focus below; embedded, Add account keeps its own.
        let focus = (!self.embedded).then(|| self.focus.keep(window, cx));
        // The code field, once there is one to type into.
        if let (
            false,
            Step::Url {
                device_code: None,
                sent: false,
                ..
            },
        ) = (self.code_focused, &self.step)
        {
            self.code_focused = true;
            window.focus(&self.code.focus_handle(cx), cx);
        }
        let theme = cx.theme().clone();
        let p = crate::page::pal(cx);
        let dens = crate::theme::density(cx);
        // `.hint`: 13px, 1.6, `--fa`.
        let hint = move |t: String| {
            div()
                .text_size(z(13.))
                .line_height(relative(1.6))
                .text_color(p.fa)
                .child(t)
        };
        // `.btn` / `.btn.pri` / `.btn.gh` (`page::btn`).
        let button = move |id: &'static str, label: &'static str, kind: Btn| {
            let (bg, fg, hover) = match kind {
                Btn::Primary => (p.solid, p.on_solid, p.solid_hover),
                Btn::Ghost => (transparent_black(), p.mu, p.fill),
                _ => (p.fill, p.tx, p.fill2),
            };
            div()
                .id(id)
                .a11y_button(label)
                .flex_none()
                .min_h(z(32. * dens))
                .px(z(13.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(z(8.))
                .bg(bg)
                .text_size(z(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |d| {
                    let d = d.bg(hover);
                    if kind == Btn::Ghost {
                        d.text_color(p.tx)
                    } else {
                        d
                    }
                })
                .child(label)
        };
        let title = match &self.step {
            Step::Done(_) => format!("{} is signed in", self.name),
            _ => format!("Sign in to {} as {}", self.service, self.name),
        };
        let mut body: Vec<AnyElement> = vec![];
        let mut actions: Vec<AnyElement> = vec![];
        match &self.step {
            Step::Starting => {
                body.push(hint("Starting the sign-in…".into()).into_any_element());
                actions.push(
                    button("login-cancel", "Cancel", Btn::Ghost)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(LoginEvent::Close)))
                        .into_any_element(),
                );
            }
            Step::Url {
                url,
                sent,
                device_code,
            } => {
                let (open, copy) = (url.clone(), url.clone());
                let link = div()
                    .flex()
                    .gap_2()
                    .child(
                        button("login-open", "Open sign-in page", Btn::Plain)
                            .on_click(move |_, _, cx| cx.open_url(&open)),
                    )
                    .child(button("login-copy", "Copy link", Btn::Plain).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                        },
                    ));
                if let Some(code) = device_code {
                    let copy_code = code.clone();
                    body.push(
                        hint("Open the sign-in page and enter this one-time code there.".into())
                            .into_any_element(),
                    );
                    body.push(
                        // `.login-device`: the code large in a bordered box, 10 from its button.
                        div()
                            .flex()
                            .items_center()
                            .gap(z(10.))
                            .child(
                                div()
                                    .px(z(12.))
                                    .py(z(8.))
                                    .rounded(z(8.))
                                    .border_1()
                                    .border_color(theme.foreground.opacity(0.13))
                                    .bg(theme.popover)
                                    .font_family(crate::terminal::mono(cx))
                                    .text_size(z(20.))
                                    .child(code.clone()),
                            )
                            .child(button("login-copy-code", "Copy code", Btn::Plain).on_click(
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_code.clone(),
                                    ))
                                },
                            ))
                            .into_any_element(),
                    );
                    body.push(link.into_any_element());
                    body.push(
                        hint("This moves on by itself once you finish in the browser.".into())
                            .into_any_element(),
                    );
                } else {
                    body.push(
                        hint(
                            "Your browser opens Claude’s sign-in page. If it didn’t, open it here."
                                .into(),
                        )
                        .into_any_element(),
                    );
                    body.push(link.into_any_element());
                    // `.login-code`: the hint over its field, 6 apart.
                    body.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(z(6.))
                            .child(hint("If the page shows a code, paste it here.".into()))
                            .child(Input::new(&self.code))
                            .into_any_element(),
                    );
                    if *sent {
                        body.push(hint("Checking the code…".into()).into_any_element());
                    }
                }
                actions.push(
                    button("login-cancel", "Cancel", Btn::Ghost)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(LoginEvent::Close)))
                        .into_any_element(),
                );
                if device_code.is_none() {
                    let can = !*sent && !self.code.read(cx).value().trim().is_empty();
                    actions.push(
                        button("login-continue", "Continue", Btn::Primary)
                            .when(!can, |d| d.opacity(0.5).cursor_default())
                            .when(can, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                            })
                            .into_any_element(),
                    );
                }
            }
            Step::Done(s) => {
                let who = [
                    Some(
                        s.email
                            .as_ref()
                            .map_or("Signed in".to_string(), |e| format!("Signed in as {e}")),
                    ),
                    s.plan.clone(),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
                body.push(hint(format!("{who}.")).into_any_element());
                actions.push(
                    button("login-done", "Done", Btn::Primary)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(LoginEvent::Close)))
                        .into_any_element(),
                );
            }
            Step::Error(e) => {
                body.push(
                    div()
                        .text_sm()
                        .text_color(theme.danger)
                        .child(e.clone())
                        .into_any_element(),
                );
                actions.push(
                    button("login-terminal", "Use a terminal instead", Btn::Ghost)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(LoginEvent::UseTerminal)))
                        .into_any_element(),
                );
                actions.push(
                    button("login-retry", "Try again", Btn::Primary)
                        .on_click(cx.listener(|this, _, window, cx| this.retry(window, cx)))
                        .into_any_element(),
                );
            }
        }
        // `.login-bd`: 12 between its parts.
        let body = crate::settings::screen::dialog_body()
            .gap(z(12.))
            .children(body);
        if self.embedded {
            // Add account's sign-in step (`SignInStep`): Back at the left; Try again, Continue
            // for a pasted code, or a note that it moves on by itself.
            let back = button("login-back", "Back", Btn::Ghost)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(LoginEvent::Close)));
            let next = match &self.step {
                Step::Error(_) => button("login-retry", "Try again", Btn::Primary)
                    .on_click(cx.listener(|this, _, window, cx| this.retry(window, cx)))
                    .into_any_element(),
                Step::Url {
                    sent,
                    device_code: None,
                    ..
                } => {
                    let can = !*sent && !self.code.read(cx).value().trim().is_empty();
                    button("login-continue", "Continue", Btn::Primary)
                        .when(!can, |d| d.opacity(0.5).cursor_default())
                        .when(can, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                        })
                        .into_any_element()
                }
                // `.dlg-ft > .hint`: 12px.
                _ => hint("Moves on by itself".into())
                    .text_size(z(12.))
                    .into_any_element(),
            };
            return div()
                .flex()
                .flex_col()
                .child(body)
                .child(
                    crate::settings::screen::dialog_foot()
                        .child(back)
                        .child(div().flex_1())
                        .child(next),
                )
                .into_any_element();
        }
        let dialog = div()
            .id("login-dialog")
            .a11y_dialog(title.clone())
            .when_some(focus, |d, f| d.track_focus(&f))
            // `.dlg.w4`: 440 wide, radius 12, the 10% edge.
            .w(z(440.))
            .flex()
            .flex_col()
            .rounded(z(12.))
            .border_1()
            .border_color(theme.foreground.opacity(0.1))
            .bg(theme.popover)
            .shadow_lg()
            .text_size(z(14.))
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.emit(LoginEvent::Close);
                }
            }))
            .child(crate::settings::screen::dialog_head(None, title))
            .child(body)
            .child(crate::settings::screen::dialog_foot().children(actions))
            .into_any_element();
        // Signing in must not be lost to a stray click beside the dialog.
        hold_backdrop(dialog, window)
    }
}

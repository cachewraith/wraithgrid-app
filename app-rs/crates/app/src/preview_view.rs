//! Web preview (#74, `PreviewView.tsx`): the project's dev server and its page in a pane. The
//! server runs over pipes in the project folder (`core::preview::DevServer`) and stops with the
//! pane; the page is a system webview (Wry) that only loads addresses on this computer. Console
//! errors and failed requests are caught in the page itself (no request interception in a
//! system webview) for "Attach to chat".
//!
//! WebKitGTK embeds only into an X11 window: on native Wayland the page opens in a window of its
//! own (`page_window.rs`, ADR 0008); without XWayland the pane offers the browser.

use crate::tokens::cpx;
use std::path::PathBuf;
use wraithgrid_i18n::t;

use futures::StreamExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

mod agent;
mod annotate;
mod page_window;
mod shot;
mod world;
use gpui_webview::WebView;
use page_window::{Page, PageWindow};
use wraithgrid_core::preview::{
    detect_dev_command, is_local_url, preview_report, read_project_files, shell_launch, DevServer,
    PreviewEvent, PreviewFailure, PREVIEW_REPORT_MAX,
};

/// Posts the page's console errors, uncaught exceptions, rejections and failed requests back
/// over Wry's IPC.
const CAPTURE: &str = r#"(() => {
  const send = (m) => { try { window.ipc.postMessage(JSON.stringify(m)) } catch {} };
  const show = (x) => x instanceof Error ? `${x.name}: ${x.message}` : typeof x === 'object' ? JSON.stringify(x) : String(x);
  const error = console.error;
  console.error = (...args) => { send({ kind: 'error', message: args.map(show).join(' ') }); error.apply(console, args) };
  window.addEventListener('error', (e) => {
    const t = e.target;
    if (t && t !== window && (t.src || t.href)) send({ kind: 'request', method: 'GET', url: t.src || t.href, result: 'failed to load' });
    else send({ kind: 'error', message: (e.message || 'error') + (e.filename ? ` (${e.filename.split('/').pop()}:${e.lineno})` : '') });
  }, true);
  window.addEventListener('unhandledrejection', (e) => send({ kind: 'error', message: 'Unhandled rejection: ' + show(e.reason) }));
  const f = window.fetch;
  window.fetch = async (...args) => {
    const req = args[0];
    const url = String(req && req.url || req);
    const method = (args[1] && args[1].method || req && req.method || 'GET').toUpperCase();
    try {
      const r = await f(...args);
      if (!r.ok) send({ kind: 'request', method, url: r.url || url, result: String(r.status) });
      return r;
    } catch (err) { send({ kind: 'request', method, url, result: String(err) }); throw err }
  };
  const open = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function (method, url, ...rest) {
    this.addEventListener('loadend', () => {
      if (this.status === 0 || this.status >= 400)
        send({ kind: 'request', method: String(method).toUpperCase(), url: String(url), result: this.status ? String(this.status) : 'network error' });
    });
    return open.call(this, method, url, ...rest);
  };
})();"#;

pub enum PreviewViewEvent {
    /// Start was pressed in the form: the project's command and address.
    Save { command: String, url: String },
    /// "Attach to chat": the report for the agent, and the page's screenshot when the
    /// platform could take one (`shot.rs`).
    Attach {
        report: String,
        png: Option<Vec<u8>>,
    },
    /// Annotate's "Send to chat": the chip's label, the notes as text and the screenshot.
    Annotated {
        label: String,
        text: String,
        png: Option<Vec<u8>>,
    },
    /// The Agent switch: the project's agents may use this page, or not (`agent.rs`).
    Agent(bool),
    /// Cancel on a project with no command: the pane closes.
    Close,
}

#[derive(Clone, PartialEq)]
enum State {
    Idle,
    Starting,
    Running,
    Stopped {
        code: Option<i32>,
        error: Option<String>,
    },
}

/// What the page tells the view.
enum PageMsg {
    Ipc(String),
    /// A load was let through (redirects and frames too); then the page itself begins.
    Asked,
    Began,
    Loaded(String),
    /// A link for a new window, to an address on this computer: it opens here.
    Here(String),
    /// A link to somewhere else than this computer: the browser opens it.
    External(String),
    /// The page's own window was closed: it is only hidden.
    Shut,
}

pub struct PreviewView {
    focus: FocusHandle,
    project: String,
    cwd: PathBuf,
    command: String,
    fixed_url: String,
    state: State,
    url: Option<String>,
    /// Where the project's own server is, whatever page is open.
    server_url: Option<String>,
    log: Vec<String>,
    show_log: bool,
    editing: bool,
    server: Option<DevServer>,
    page: Option<Page>,
    page_error: Option<String>,
    /// The page's address, put in the bar at the next draw.
    pending_address: Option<String>,
    /// Shown in its pane, nothing drawn over it: a native webview covers whatever is above it.
    visible: bool,
    address: Entity<InputState>,
    _address: Subscription,
    at: String,
    errors: Vec<String>,
    failed: Vec<PreviewFailure>,
    form_command: Entity<InputState>,
    form_url: Entity<InputState>,
    source: Option<String>,
    /// A detected command, put in the form at the next draw (setting a value needs the window).
    pending_command: Option<String>,
    attach_error: Option<String>,
    /// The form's command field was focused once it showed.
    form_focused: bool,
    /// Pages loaded here, and where Back/Forward are in them (a system webview doesn't say
    /// whether it can go back).
    history: Vec<String>,
    history_at: usize,
    /// Back (-1) or Forward (1) pressed: the next load moves in the history, not on.
    stepping: i8,
    log_scroll: ScrollHandle,
    /// Annotate's notes and state (`annotate.rs`).
    ann: annotate::Annotate,
    /// What agents do with the page (`agent.rs`).
    agent: agent::Agent,
    _server_rx: Option<Task<()>>,
    _page_rx: Option<Task<()>>,
}

impl PreviewView {
    pub fn new(
        project: String,
        cwd: PathBuf,
        command: String,
        url: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (address, heard) = Self::address_box(window, cx);
        let form_command = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("npm run dev")
                .default_value(command.clone())
        });
        let form_url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("http://localhost:…")
                .default_value(url.clone())
        });
        for i in [&form_command, &form_url] {
            cx.observe(i, |_, _, cx| cx.notify()).detach();
            // Enter in either field starts, as the form's submit did.
            cx.subscribe(i, |this, _, e: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    this.submit_form(cx);
                }
            })
            .detach();
        }
        let mut view = PreviewView {
            focus: cx.focus_handle(),
            project,
            cwd,
            command,
            fixed_url: url,
            state: State::Idle,
            url: None,
            server_url: None,
            log: vec![],
            show_log: false,
            editing: false,
            server: None,
            page: None,
            page_error: None,
            pending_address: None,
            visible: true,
            address,
            _address: heard,
            at: String::new(),
            errors: vec![],
            failed: vec![],
            form_command,
            form_url,
            source: None,
            pending_command: None,
            attach_error: None,
            form_focused: false,
            history: vec![],
            history_at: 0,
            stepping: 0,
            log_scroll: ScrollHandle::new(),
            ann: Default::default(),
            agent: Default::default(),
            _server_rx: None,
            _page_rx: None,
        };
        if view.command.is_empty() {
            view.detect(cx);
        } else {
            // A project that has its command starts straight away (also after a restart).
            view.start(cx);
        }
        view
    }

    fn address_box(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Subscription) {
        let address = cx.new(|cx| InputState::new(window, cx));
        let heard = cx.subscribe_in(
            &address,
            window,
            |this, input, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => {
                    let text = input.read(cx).value().trim().to_string();
                    this.go(text, window, cx);
                }
                // A half-typed address goes back to the page's own.
                InputEvent::Blur => {
                    let at = this.at.clone();
                    input.update(cx, |i, cx| i.set_value(at, window, cx));
                }
                _ => {}
            },
        );
        (address, heard)
    }

    /// The form's command from the project's files (`detect`), when it has none yet.
    fn detect(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { detect_dev_command(&read_project_files(&cwd)) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some((command, source)) = found {
                    this.source = Some(source);
                    if this.form_command.read(cx).value().trim().is_empty() {
                        this.pending_command = Some(command);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Runs the project's command; the page opens at the fixed address, else at the first
    /// local address the server prints.
    fn start(&mut self, cx: &mut Context<Self>) {
        self.server = None;
        self.page = None;
        self.page_error = None;
        self.agent_load(false);
        self.log.clear();
        self.errors.clear();
        self.failed.clear();
        self.url = is_local_url(&self.fixed_url).then(|| self.fixed_url.clone());
        self.server_url = self.url.clone();
        self.state = State::Starting;
        self.history.clear();
        self.history_at = 0;
        self.stepping = 0;
        let (file, args) = shell_launch(
            &self.command,
            cfg!(windows),
            std::env::var("ComSpec").ok().as_deref(),
        );
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<PreviewEvent>();
        let env = crate::runtime::spawn_env();
        match DevServer::start(&file, &args, &self.cwd, &env, move |e| {
            let _ = tx.unbounded_send(e);
        }) {
            Ok(server) => self.server = Some(server),
            Err(e) => {
                self.state = State::Stopped {
                    code: None,
                    error: Some(e),
                };
                return cx.notify();
            }
        }
        self._server_rx = Some(cx.spawn(async move |this, cx| {
            while let Some(e) = rx.next().await {
                if this
                    .update(cx, |this, cx| this.server_event(e, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn server_event(&mut self, e: PreviewEvent, cx: &mut Context<Self>) {
        match e {
            PreviewEvent::Log(line) => {
                self.log.push(line);
                let over = self.log.len().saturating_sub(500);
                self.log.drain(..over);
                // The newest line stays in view.
                self.log_scroll.scroll_to_bottom();
                if self.state == State::Starting && self.url.is_some() {
                    self.state = State::Running;
                }
            }
            PreviewEvent::Url(url) => {
                self.server_url.get_or_insert_with(|| url.clone());
                if self.url.is_none() {
                    self.url = Some(url);
                }
                self.state = State::Running;
            }
            PreviewEvent::Exit { code, error } => {
                self.server = None;
                self.state = State::Stopped { code, error };
            }
        }
        cx.notify();
    }

    /// Ends the dev server now (the app quits).
    pub fn stop_server(&mut self) {
        if let Some(s) = self.server.take() {
            s.stop();
        }
    }

    /// The dev server runs: Some(true) while it starts (the Running page lists it).
    pub fn server_state(&self) -> Option<bool> {
        match self.state {
            State::Starting => Some(true),
            State::Running => Some(false),
            _ => None,
        }
    }

    /// Its address and the last `lines` of its log (the Running page's viewer).
    pub fn peek(&self, lines: usize) -> (Option<String>, Vec<String>) {
        let from = self.log.len().saturating_sub(lines);
        (self.url.clone(), self.log[from..].to_vec())
    }

    /// Stop from the Running page: the server ends and the pane says so.
    pub fn stop_now(&mut self, cx: &mut Context<Self>) {
        self.stop_server();
        self.state = State::Stopped {
            code: None,
            error: None,
        };
        cx.notify();
    }

    /// The pane goes on in another window (#280). The server runs on; the page, a child of the
    /// window it was in, is loaded again there. A page in a window of its own stays.
    pub fn attach_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Page::Pane(w)) = &self.page {
            w.update(cx, |w, _| w.hide());
            self.agent_load(false);
            self.page = None;
            if !self.at.is_empty() {
                self.url = Some(self.at.clone());
            }
        }
        (self.address, self._address) = Self::address_box(window, cx);
        self.pending_address = Some(self.at.clone());
        cx.notify();
    }

    /// The pane is on screen with nothing over it, or not.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            if let Some(Page::Pane(w)) = &self.page {
                w.update(cx, |w, _| if visible { w.show() } else { w.hide() });
            }
        }
    }

    /// The page can be seen: its pane, or its own window.
    fn on_screen(&self) -> bool {
        match &self.page {
            Some(Page::Own(w)) => w.shown(),
            _ => self.visible,
        }
    }

    /// Why the server isn't running, when it could not start.
    fn last_words(&self) -> Option<String> {
        match &self.state {
            State::Stopped { error, .. } => error.clone(),
            _ => None,
        }
    }

    /// Makes the page's webview once there is an address to show.
    fn ensure_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.url.clone() else { return };
        if self.page.is_some() || self.page_error.is_some() {
            return;
        }
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<PageMsg>();
        let (ipc, nav, ext, new, shut) = (tx.clone(), tx.clone(), tx.clone(), tx.clone(), tx);
        let builder = wry::WebViewBuilder::new()
            .with_url(&url)
            .with_initialization_script(CAPTURE)
            .with_ipc_handler(move |req| {
                let _ = ipc.unbounded_send(PageMsg::Ipc(req.body().clone()));
            })
            .with_on_page_load_handler(move |event, url| {
                let _ = nav.unbounded_send(match event {
                    wry::PageLoadEvent::Started => PageMsg::Began,
                    wry::PageLoadEvent::Finished => PageMsg::Loaded(url),
                });
            })
            // Only addresses on this computer load here; others go to the browser.
            .with_navigation_handler(move |url| {
                let here = is_local_url(&url) || url.starts_with("about:");
                let _ = ext.unbounded_send(if here {
                    PageMsg::Asked
                } else {
                    PageMsg::External(url)
                });
                here
            })
            // No second window, which none of this would watch.
            .with_new_window_req_handler(move |url, _| {
                let _ = new.unbounded_send(if is_local_url(&url) {
                    PageMsg::Here(url)
                } else if url.starts_with("http") {
                    PageMsg::External(url)
                } else {
                    // `window.open()` with nothing in it, or an address the browser can't open.
                    return wry::NewWindowResponse::Deny;
                });
                wry::NewWindowResponse::Deny
            });
        let page = if PageWindow::needed(window) {
            let title = t!("Preview · {project}", project = self.project);
            let shut = move || {
                let _ = shut.unbounded_send(PageMsg::Shut);
            };
            PageWindow::open(builder, &title, shut, cx).map(|w| Page::Own(Box::new(w)))
        } else {
            WebView::build(builder, window, cx)
                .map(|w| {
                    if !self.visible {
                        // Never drawn yet, so without a size: a page an agent opens lays out.
                        let _ = w.raw().set_bounds(wry::Rect {
                            position: wry::dpi::LogicalPosition::new(0., 0.).into(),
                            size: wry::dpi::LogicalSize::new(1200., 800.).into(),
                        });
                    }
                    let w = cx.new(|_| w);
                    if !self.visible {
                        w.update(cx, |w, _| w.hide());
                    }
                    Page::Pane(w)
                })
                .map_err(|e| e.to_string())
        };
        match page {
            Ok(p) => {
                if let Some(raw) = p.raw(cx) {
                    world::prepare(raw);
                }
                self.page = Some(p);
            }
            Err(e) => self.page_error = Some(e),
        }
        self.at = url.clone();
        self.address
            .update(cx, |i, cx| i.set_value(url, window, cx));
        // Not bound to this window: the page in its own goes on while the app is in the tray.
        self._page_rx = Some(cx.spawn(async move |this, cx| {
            while let Some(m) = rx.next().await {
                if this.update(cx, |this, cx| this.page_msg(m, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    fn page_msg(&mut self, m: PageMsg, cx: &mut Context<Self>) {
        match m {
            PageMsg::Asked => return self.agent_load_asked(cx),
            PageMsg::Began => {
                self.agent_load(true);
                // A new page (or the same one again) starts a new report, with what goes wrong
                // while it loads.
                self.errors.clear();
                self.failed.clear();
            }
            PageMsg::Shut => {}
            PageMsg::Here(url) => {
                if let Some(w) = self.page.as_ref().and_then(|p| p.raw(cx)) {
                    let _ = w.load_url(&url);
                }
            }
            PageMsg::Loaded(url) => {
                self.agent_load(false);
                self.moved_to(&url);
                self.at = url.clone();
                // A new document: the picker starts again in it.
                if self.ann.on {
                    self.annotate_begin(cx);
                }
                self.pending_address = Some(url);
                self.agent_watch(cx);
            }
            PageMsg::External(url) => {
                if !self.agent_refuses(&url, cx) {
                    cx.open_url(&url)
                }
            }
            PageMsg::Ipc(body) => {
                let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
                if v.get("wgAnnotate").is_some() {
                    return self.annotate_msg(&v["wgAnnotate"], cx);
                }
                let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                if matches!(v["kind"].as_str(), Some("error" | "request")) {
                    self.agent_problem();
                }
                match v["kind"].as_str() {
                    Some("error") => self.errors.push(s("message")),
                    Some("request") => self.failed.push(PreviewFailure {
                        method: s("method"),
                        url: s("url"),
                        result: s("result"),
                    }),
                    _ => {}
                }
                let over = self.errors.len().saturating_sub(PREVIEW_REPORT_MAX);
                self.errors.drain(..over);
                let over = self.failed.len().saturating_sub(PREVIEW_REPORT_MAX);
                self.failed.drain(..over);
            }
        }
        cx.notify();
    }

    /// The address bar: a local address loads here, anything else opens in the browser.
    fn go(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let url = if text.contains("://") {
            text
        } else {
            format!("http://{text}")
        };
        if is_local_url(&url) {
            if let Some(w) = self.page.as_ref().and_then(|p| p.raw(cx)) {
                let _ = w.load_url(&url);
            }
        } else {
            cx.open_url(&url);
            let at = self.at.clone();
            self.address.update(cx, |i, cx| i.set_value(at, window, cx));
        }
    }

    /// A page finished loading: one step back or forward if that was asked, else a new entry
    /// after the current one.
    fn moved_to(&mut self, url: &str) {
        let step = std::mem::take(&mut self.stepping);
        let to = self.history_at as isize + step as isize;
        if step != 0 && to >= 0 && self.history.get(to as usize).map(String::as_str) == Some(url) {
            self.history_at = to as usize;
            return;
        }
        if self.history.get(self.history_at).map(String::as_str) == Some(url) {
            return; // A reload.
        }
        if !self.history.is_empty() {
            self.history.truncate(self.history_at + 1);
        }
        self.history.push(url.to_string());
        self.history_at = self.history.len() - 1;
    }

    fn can_go(&self, step: isize) -> bool {
        let to = self.history_at as isize + step;
        to >= 0 && (to as usize) < self.history.len()
    }

    /// Start in the form (its button or Enter): saved for the project, then run.
    fn submit_form(&mut self, cx: &mut Context<Self>) {
        let command = self.form_command.read(cx).value().trim().to_string();
        let url = self.form_url.read(cx).value().trim().to_string();
        if command.is_empty() || !(url.is_empty() || is_local_url(&url)) {
            return;
        }
        cx.emit(PreviewViewEvent::Save {
            command: command.clone(),
            url: url.clone(),
        });
        self.command = command;
        self.fixed_url = url;
        self.editing = false;
        self.form_focused = false;
        self.start(cx);
    }

    /// "Attach to chat": the page's screenshot (with Annotate's pins when it is on) and the
    /// report; the report alone where the platform can't take one.
    fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture_page(window, cx, |this, png, cx| {
            let url = if this.at.is_empty() {
                this.url.clone().unwrap_or_default()
            } else {
                this.at.clone()
            };
            let size = this.page.as_ref().map(|p| p.size(cx));
            let (_, report) = preview_report(&url, size, &this.errors, &this.failed);
            cx.emit(PreviewViewEvent::Attach { report, png });
        });
    }

    /// What the window answered to "Attach to chat": an error to show, or None.
    pub fn set_attach_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.attach_error = error;
        cx.notify();
    }
}

impl EventEmitter<PreviewViewEvent> for PreviewView {}

impl Focusable for PreviewView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PreviewView {
    /// The pane header's word for the dev server (`PREVIEW_WORD`), and whether it warns.
    pub fn state_word(&self) -> (&'static str, bool) {
        match self.state {
            // An address opened by an agent, without the project's server.
            State::Idle if self.url.is_some() => (t!("Open"), false),
            State::Idle => (t!("Not started"), false),
            State::Starting => (t!("Starting"), false),
            State::Running => (t!("Running"), false),
            State::Stopped { .. } => (t!("Stopped"), true),
        }
    }
}

impl Drop for PreviewView {
    fn drop(&mut self) {
        if let Some(s) = self.server.take() {
            s.stop();
        }
    }
}

/// `.btn.gh`: the preview's quiet buttons.
fn button(id: impl Into<SharedString>, label: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    crate::page::btn(
        ElementId::Name(id.into()),
        label,
        None,
        crate::page::Btn::Ghost,
        false,
        true,
        cx,
    )
}

/// The folder as the pane stores it: the home folder as `~`.
fn cwd_label(cwd: &std::path::Path) -> String {
    let home = wraithgrid_core::paths::home_dir();
    match cwd.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => cwd.display().to_string(),
    }
}

/// A tooltip with `text`.
fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| crate::tooltip::tip(text).build(window, cx)
}

/// `.icon-btn.sm` in the toolbar: a 24px square with its icon; the label is its tooltip and
/// name.
fn tool_btn(
    id: &'static str,
    label: &'static str,
    icon: Svg,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    crate::page::icon_shape(id, label, None, 24., enabled, cx)
        .tooltip(tip(label))
        .child(icon)
}

/// `IconBack`, mirrored for Forward (`.pv-fwd svg { transform: scaleX(-1) }`).
fn back_icon(forward: bool, color: Hsla) -> Svg {
    let body = crate::icons_svg::icon_body("Back").unwrap_or_default();
    let body = if forward {
        format!(r#"<g transform="matrix(-1 0 0 1 16 0)">{body}</g>"#)
    } else {
        body.to_string()
    };
    crate::icons::stroke(&body, cpx(14.), color)
}

impl Render for PreviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(command) = self.pending_command.take() {
            self.form_command
                .update(cx, |i, cx| i.set_value(command, window, cx));
        }
        if let Some(url) = self.pending_address.take() {
            self.address
                .update(cx, |i, cx| i.set_value(url, window, cx));
        }
        let theme = cx.theme().clone();
        let muted = |t: String| div().text_xs().text_color(theme.muted_foreground).child(t);
        let mono = crate::terminal::mono(cx);
        if self.editing
            || (self.state == State::Idle && self.command.is_empty() && self.url.is_none())
        {
            if !self.form_focused {
                self.form_focused = true;
                window.focus(&self.form_command.focus_handle(cx), cx);
            }
            let command = self.form_command.read(cx).value().trim().to_string();
            let url = self.form_url.read(cx).value().trim().to_string();
            let url_ok = url.is_empty() || is_local_url(&url);
            let can = !command.is_empty() && url_ok;
            // `.pv-start`: the form centred, 420px wide, 12px between its parts.
            let fa = theme.muted_foreground.opacity(0.72);
            let label = |words: &'static str, note: Option<String>| {
                div()
                    .flex()
                    .text_size(cpx(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground)
                    .child(words)
                    .when_some(note, |d, n| {
                        d.child(div().font_family(mono.clone()).text_color(fa).child(n))
                    })
            };
            return div()
                .id("pv-start")
                .track_focus(&self.focus)
                .size_full()
                .p(cpx(20.))
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.background)
                .child(
                    div()
                        .w(cpx(420.))
                        .max_w_full()
                        .flex()
                        .flex_col()
                        .gap(cpx(12.))
                        .child(
                            div()
                                .text_size(cpx(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(t!("Run {project}'s dev server", project = self.project)),
                        )
                        .child(
                            div()
                                .mt(cpx(-6.))
                                .flex()
                                .flex_wrap()
                                .text_size(cpx(12.))
                                .text_color(fa)
                                .child(format!("{}\u{a0}", t!("Runs in")))
                                .child(div().font_family(mono.clone()).child(cwd_label(&self.cwd)))
                                .child(t!("; stops when this pane closes.")),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(cpx(6.))
                                .child(label(
                                    t!("Command"),
                                    self.source
                                        .as_ref()
                                        .map(|s| format!("\u{a0}{}", t!("· from {s}", s = s))),
                                ))
                                .child(crate::page::field(&self.form_command, true, false, cx)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(cpx(6.))
                                .child(label(
                                    t!("Address"),
                                    Some(
                                        format!(
                                            "\u{a0}{}",
                                            t!("· read from the server's output when empty")
                                        )
                                        .into(),
                                    ),
                                ))
                                .child(crate::page::field(&self.form_url, true, !url_ok, cx)),
                        )
                        .child(self.agent_row(cx))
                        .when(!url_ok, |d| {
                            d.child(
                                div()
                                    .text_size(cpx(12.))
                                    .text_color(theme.warning)
                                    .child(t!("Only an address on this computer (localhost).")),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .gap(cpx(8.))
                                .child(
                                    crate::page::btn(
                                        "pv-go",
                                        t!("Start"),
                                        None,
                                        crate::page::Btn::Primary,
                                        false,
                                        can,
                                        cx,
                                    )
                                    .when(can, |d| {
                                        d.on_click(
                                            cx.listener(|this, _, _, cx| this.submit_form(cx)),
                                        )
                                    }),
                                )
                                .child(button("pv-cancel", t!("Cancel"), cx).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        if this.command.is_empty() {
                                            cx.emit(PreviewViewEvent::Close);
                                        } else {
                                            this.editing = false;
                                            this.form_focused = false;
                                            cx.notify();
                                        }
                                    }),
                                )),
                        ),
                )
                .into_any_element();
        }
        self.ensure_page(window, cx);
        let stopped = matches!(self.state, State::Stopped { .. });
        let problems = self.errors.len() + self.failed.len();
        // `.pv-log`: 140px under the page, or the rest of the pane while it waits for an
        // address.
        let log_fills = self.url.is_none();
        let log = div()
            .id("pv-log")
            .role(Role::Log)
            .aria_label(t!("Server log"))
            .when(log_fills, |d| d.flex_1().min_h(px(0.)))
            .when(!log_fills, |d| d.flex_none().h(cpx(140.)))
            .overflow_y_scroll()
            .track_scroll(&self.log_scroll)
            .px(cpx(12.))
            .py(cpx(8.))
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.muted)
            .font_family(mono.clone())
            .text_size(cpx(12.))
            .line_height(cpx(17.6))
            .text_color(theme.muted_foreground)
            .child(if self.log.is_empty() {
                t!("No output yet.").to_string()
            } else {
                self.log.join("\n")
            });
        div()
            .id("pv")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .when_some(
                match &self.state {
                    State::Stopped { code, error } => Some((*code, error.clone())),
                    _ => None,
                },
                |d, (code, error)| {
                    // `.pv-bar` (a status): the words, the exit code, then the buttons.
                    d.child(
                        div()
                            .id("pv-stopped").role(Role::Status)
                            .flex_none()
                            .pl(cpx(14.))
                            .pr(cpx(8.))
                            .py(cpx(6.))
                            .flex()
                            .items_center()
                            .gap(cpx(8.))
                            .text_size(cpx(12.))
                            .border_b_1()
                            .border_color(theme.foreground.opacity(0.08))
                            .child(error.unwrap_or_else(|| t!("The dev server stopped.").into()))
                            .when_some(code, |d, c| {
                                d.child(
                                    div()
                                        .font_family(mono.clone())
                                        .text_size(cpx(12.))
                                        .text_color(theme.danger)
                                        .child(t!("exit {c}", c = c)),
                                )
                            })
                            .child(div().flex_1())
                            .child(button("pv-edit", t!("Edit command"), cx).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.editing = true;
                                    cx.notify();
                                },
                            )))
                            .child(
                                button(
                                    "pv-log-btn",
                                    if self.show_log { t!("Hide log") } else { t!("Show log") },
                                    cx,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_log = !this.show_log;
                                    cx.notify();
                                })),
                            )
                            .child(
                                crate::page::btn(
                                    "pv-restart",
                                    t!("Restart"),
                                    Some("Restart"),
                                    crate::page::Btn::Plain,
                                    false,
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                            ),
                    )
                },
            )
            .when(self.url.is_some(), |d| {
                let at = self.at.clone();
                let (can_back, can_fwd) = (self.can_go(-1), self.can_go(1));
                // `.pv-tb`: 36px; icon buttons, the address, then Annotate, Log, Attach.
                let p = crate::page::pal(cx);
                d.child(
                    div()
                        .flex_none()
                        .h(cpx(36.))
                        .px(cpx(6.))
                        .flex()
                        .items_center()
                        .gap(cpx(2.))
                        .border_b_1()
                        .border_color(p.hair)
                        .child(
                            tool_btn("pv-back", t!("Back"), back_icon(false, p.mu), can_back, cx)
                                .when(can_back, |d| {
                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.page.as_ref().and_then(|p| p.raw(cx)) {
                                            let _ = w.evaluate_script("history.back();");
                                            this.stepping = -1;
                                        }
                                    }))
                                }),
                        )
                        .child(
                            tool_btn("pv-fwd", t!("Forward"), back_icon(true, p.mu), can_fwd, cx)
                                .when(can_fwd, |d| {
                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.page.as_ref().and_then(|p| p.raw(cx)) {
                                            let _ = w.evaluate_script("history.forward();");
                                            this.stepping = 1;
                                        }
                                    }))
                                }),
                        )
                        .child(
                            tool_btn(
                                "pv-reload",
                                t!("Reload"),
                                crate::icons::named("Restart", cpx(14.), p.mu).unwrap_or_else(svg),
                                true,
                                cx,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.page.as_ref().and_then(|p| p.raw(cx)) {
                                    let _ = w.reload();
                                }
                            })),
                        )
                        // `.pv-url`: 24px on the raised fill, no border, mono 11.5px.
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .h(cpx(24.))
                                .mx(cpx(6.))
                                .px(cpx(8.))
                                .flex()
                                .items_center()
                                .rounded(crate::tokens::r2())
                                .bg(theme.muted)
                                .font_family(mono.clone())
                                .text_size(cpx(12.))
                                .text_color(p.mu)
                                .child(
                                    Input::new(&self.address)
                                        .appearance(false)
                                        .px_0()
                                        .text_size(cpx(12.)),
                                ),
                        )
                        .child(
                            tool_btn(
                                "pv-open",
                                t!("Open in browser"),
                                crate::icons::named("Export", cpx(14.), p.mu).unwrap_or_else(svg),
                                true,
                                cx,
                            )
                            .on_click(move |_, _, cx| cx.open_url(&at)),
                        )
                        .child(self.agent_button(cx))
                        .child(self.annotate_button(cx))
                        .child(
                            crate::page::btn(
                                "pv-log-tb",
                                t!("Log"),
                                Some("List"),
                                crate::page::Btn::Ghost,
                                false,
                                true,
                                cx,
                            )
                            .aria_toggled(if self.show_log {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .when(self.show_log, |d| d.bg(theme.list_active).text_color(p.tx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_log = !this.show_log;
                                cx.notify();
                            })),
                        )
                        .child({
                            let tip_text: SharedString = self.attach_error.clone().map_or(
                                t!("Screenshot, console errors and failed requests into the chat")
                                    .into(),
                                SharedString::from,
                            );
                            crate::page::btn(
                                "pv-attach",
                                t!("Attach to chat"),
                                Some("Paperclip"),
                                crate::page::Btn::Ghost,
                                false,
                                true,
                                cx,
                            )
                            .when(problems > 0, |d| {
                                d.child(
                                    div()
                                        .id("pv-count").aria_label(t!("{n} problems", n = problems))
                                        .font_family(mono.clone())
                                        .text_size(cpx(12.))
                                        .text_color(p.err)
                                        .child(problems.to_string()),
                                )
                            })
                            .tooltip(move |window, cx| {
                                crate::tooltip::tip(tip_text.clone())
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| this.attach(window, cx)))
                        }),
                )
            })
            .when_some(self.attach_error.clone(), |d, e| {
                d.child(
                    div()
                        .id("pv-attach-error").role(Role::Alert)
                        .flex_none()
                        .pl(cpx(14.))
                        .pr(cpx(8.))
                        .py(cpx(6.))
                        .text_size(cpx(12.))
                        .border_b_1()
                        .border_color(theme.foreground.opacity(0.08))
                        .child(e),
                )
            })
            // Under the toolbar, above the page (`AnnotateBar`).
            .children(self.agent_bar(cx).filter(|_| self.url.is_some()))
            .children(self.annotate_bar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .when(stopped, |d| d.opacity(0.35))
                    .child(match (&self.url, &self.page, &self.page_error) {
                        (Some(_), Some(Page::Pane(w)), _) => div().size_full().child(w.clone()),
                        (Some(url), Some(Page::Own(w)), _) => {
                            let url = if self.at.is_empty() { url } else { &self.at }.clone();
                            let shown = w.shown();
                            div()
                                .size_full()
                                .p_6()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(if shown {
                                    t!("The page is in its own window.")
                                } else {
                                    t!("The page's window is closed; the page goes on.")
                                })
                                .child(muted(
                                    t!("On Wayland the page can't be drawn inside this pane. Agent, \
                                     Annotate and Attach to chat work with that window.")
                                        .into(),
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(button("pv-window", t!("Show window"), cx).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(Page::Own(w)) = &this.page {
                                                    w.present();
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(
                                            button("pv-browser", t!("Open in browser"), cx)
                                                .on_click(move |_, _, cx| cx.open_url(&url)),
                                        ),
                                )
                        }
                        (Some(url), None, Some(_)) => {
                            let url = url.clone();
                            div()
                                .size_full()
                                .p_6()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(div().child(t!("The dev server runs at {url}.", url = url)))
                                .child(muted(
                                    t!("This window can't show web pages here: the page view needs X11, or XWayland on Wayland.")
                                        .into(),
                                ))
                                .child(
                                    div().flex().child(
                                        button("pv-browser", t!("Open in browser"), cx)
                                            .on_click(move |_, _, cx| cx.open_url(&url)),
                                    ),
                                )
                        }
                        // `.pv-wait`: centred, 12px in the faint colour, the command in mono.
                        _ => div()
                            .size_full()
                            .px(cpx(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(cpx(12.))
                            .text_color(theme.muted_foreground.opacity(0.72))
                            .when(!stopped, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .justify_center()
                                        .child(format!("{}\u{a0}", t!("Starting")))
                                        .child(
                                            div()
                                                .font_family(mono.clone())
                                                .child(self.command.clone()),
                                        )
                                        .child(
                                            t!("… the page opens at the first local address it prints."),
                                        ),
                                )
                            }),
                    }),
            )
            .when(
                self.show_log || (self.url.is_none() && !self.log.is_empty()),
                |d| d.child(log),
            )
            .into_any_element()
    }
}

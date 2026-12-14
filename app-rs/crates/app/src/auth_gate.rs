//! The full-window sign-in gate (`AuthGate.tsx`): until there is a Wraithgrid session the
//! window shows only this; agents keep running underneath. One task per screen: sign in;
//! create an account → confirm the email (six boxes, sent by themselves); forgot password →
//! email → code → new password. Google / GitHub open the browser; the rest happens here.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::a11y::A11y as _;
use crate::cloud::Cloud;
use gpui_kit::base::{OtpEvent, OtpInput, OtpState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_cloud::ApiError;

/// Same rules as the server (`MIN_PASSWORD_LENGTH`, `OTP_LENGTH`; `lib/auth-forms.ts`).
pub const MIN_PASSWORD: usize = 12;
pub const MAX_PASSWORD: usize = 128;
pub const OTP_LENGTH: usize = 6;
/// Seconds before another code may be asked for (the server allows 3 a minute).
pub const RESEND_WAIT: u64 = 30;

/// Server answers that mean the code was wrong or gone: the boxes clear for another try.
const CODE_ERRORS: [&str; 3] = ["invalid_code", "code_expired", "too_many_attempts"];

pub fn email_problem(email: &str) -> Option<&'static str> {
    let e = email.trim();
    if e.is_empty() {
        return Some("Enter your email.");
    }
    // `^[^\s@]+@[^\s@]+\.[^\s@]+$`
    let ok = (|| {
        let (local, domain) = e.split_once('@')?;
        let (host, tld) = domain.rsplit_once('.')?;
        let clean =
            |s: &str| !s.is_empty() && !s.contains(['@']) && !s.contains(char::is_whitespace);
        (clean(local) && clean(host) && clean(tld)).then_some(())
    })();
    ok.is_none()
        .then_some("That email address looks incomplete.")
}

/// For a new password: long enough, and the same twice when a confirmation is given.
pub fn new_password_problem(password: &str, confirm: Option<&str>) -> Option<String> {
    let n = password.chars().count();
    if n < MIN_PASSWORD {
        return Some(format!("Use at least {MIN_PASSWORD} characters."));
    }
    if n > MAX_PASSWORD {
        return Some(format!("Use at most {MAX_PASSWORD} characters."));
    }
    if confirm.is_some_and(|c| c != password) {
        return Some("The passwords don't match.".into());
    }
    None
}

pub fn name_problem(name: &str) -> Option<&'static str> {
    let n = name.trim();
    if n.is_empty() {
        Some("Enter your name.")
    } else if n.chars().count() > 100 {
        Some("Use at most 100 characters.")
    } else {
        None
    }
}

pub fn code_complete(code: &str) -> bool {
    code.len() == OTP_LENGTH && code.chars().all(|c| c.is_ascii_digit())
}

/// What may be pasted into the code: digits only, at most six ("123 456" → "123456").
pub fn clean_code(input: &str) -> String {
    input
        .chars()
        .filter(char::is_ascii_digit)
        .take(OTP_LENGTH)
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    SignIn,
    SignUp,
    Verify,
    Forgot,
    ResetCode,
    ResetPassword,
}

impl Screen {
    /// Where "Back" goes.
    fn back(self) -> Option<Screen> {
        match self {
            Screen::SignIn => None,
            Screen::SignUp | Screen::Verify | Screen::Forgot => Some(Screen::SignIn),
            Screen::ResetCode => Some(Screen::Forgot),
            Screen::ResetPassword => Some(Screen::ResetCode),
        }
    }

    /// "Step N of 3" on the forgot-password screens.
    fn step(self) -> Option<u8> {
        match self {
            Screen::Forgot => Some(1),
            Screen::ResetCode => Some(2),
            Screen::ResetPassword => Some(3),
            _ => None,
        }
    }

    /// Title, submit words, and the words while it runs.
    fn copy(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Screen::SignIn => ("Sign in to Wraithgrid", "Sign in", "Signing in…"),
            Screen::SignUp => ("Create your account", "Create account", "Creating account…"),
            Screen::Verify => ("Check your email", "Confirm email", "Checking code…"),
            Screen::Forgot => ("Reset your password", "Send code", "Sending code…"),
            Screen::ResetCode => ("Enter the code", "Continue", "Checking code…"),
            Screen::ResetPassword => (
                "Choose a new password",
                "Save password and sign in",
                "Saving…",
            ),
        }
    }

    fn code(self) -> bool {
        matches!(self, Screen::Verify | Screen::ResetCode)
    }
}

/// One server call of the gate.
#[derive(Clone)]
enum Call {
    SignIn(String, String),
    SignUp(String, String, String),
    Verify(String, String),
    Forgot(String),
    ResetCheck(String, String),
    ResetConfirm(String, String, String),
    Resend { reset: bool, email: String },
}

pub enum AuthGateEvent {
    SignedIn,
}

pub struct AuthGate {
    cloud: Arc<Cloud>,
    screen: Screen,
    name: Entity<InputState>,
    email: Entity<InputState>,
    password: Entity<InputState>,
    confirm: Entity<InputState>,
    otp: Entity<OtpState>,
    show_password: bool,
    code_bad: bool,
    /// The reset code that passed step 2, used again by step 3.
    reset_code: String,
    busy: bool,
    error: Option<String>,
    notice: Option<String>,
    /// Another code may be asked for from then.
    resend_at: Option<Instant>,
    providers: Vec<String>,
    /// The browser sign-in waiting: its cancel flag.
    browser: Option<Arc<AtomicBool>>,
    _subs: Vec<Subscription>,
    _task: Option<Task<()>>,
    _tick: Option<Task<()>>,
    _providers: Task<()>,
}

impl EventEmitter<AuthGateEvent> for AuthGate {}

impl AuthGate {
    pub fn new(cloud: Arc<Cloud>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |masked: bool, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).masked(masked))
        };
        let name = field(false, window, cx);
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("you@example.com"));
        let password = field(true, window, cx);
        let confirm = field(true, window, cx);
        let otp = cx.new(|cx| OtpState::new(OTP_LENGTH, window, cx));
        let enter = |this: &mut Self,
                     _: &Entity<InputState>,
                     e: &InputEvent,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            match e {
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                InputEvent::Change if this.error.is_some() && !this.busy => {
                    this.error = None;
                    cx.notify();
                }
                _ => {}
            }
        };
        let mut subs: Vec<Subscription> = [&name, &email, &password, &confirm]
            .into_iter()
            .map(|f| cx.subscribe_in(f, window, enter))
            .collect();
        subs.push(
            cx.subscribe_in(&otp, window, |this, _, e: &OtpEvent, window, cx| {
                match e {
                    OtpEvent::Change => {
                        this.code_bad = false;
                        cx.notify();
                    }
                    // The boxes send by themselves once all six digits are in.
                    OtpEvent::Complete => this.submit(window, cx),
                    _ => {}
                }
            }),
        );
        window.focus(&email.focus_handle(cx), cx);
        let c = cloud.clone();
        // Google / GitHub show only when the server has them set up (none offline).
        let providers = cx.spawn(async move |this, cx| {
            let p = cx.background_spawn(async move { c.providers() }).await;
            let _ = this.update(cx, |this, cx| {
                this.providers = p;
                cx.notify();
            });
        });
        AuthGate {
            cloud,
            screen: Screen::SignIn,
            name,
            email,
            password,
            confirm,
            otp,
            show_password: false,
            code_bad: false,
            reset_code: String::new(),
            busy: false,
            error: None,
            notice: None,
            resend_at: None,
            providers: Vec::new(),
            browser: None,
            _subs: subs,
            _task: None,
            _tick: None,
            _providers: providers,
        }
    }

    fn text(&self, f: &Entity<InputState>, cx: &App) -> String {
        f.read(cx).value().to_string()
    }

    fn mail(&self, cx: &App) -> String {
        self.text(&self.email, cx).trim().to_string()
    }

    fn code(&self, cx: &App) -> String {
        self.otp.read(cx).value().to_string()
    }

    fn clear_code(&mut self, bad: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.otp.update(cx, |o, cx| o.set_value("", window, cx));
        self.code_bad = bad;
    }

    /// To another screen: passwords and the code cleared, the first field focused.
    fn go(
        &mut self,
        next: Screen,
        notice: Option<String>,
        error: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.screen = next;
        self.notice = notice;
        let bad = error.is_some();
        self.error = error;
        for f in [self.password.clone(), self.confirm.clone()] {
            f.update(cx, |f, cx| f.set_value("", window, cx));
        }
        self.set_shown(false, window, cx);
        self.clear_code(bad, window, cx);
        let focus = match next {
            Screen::SignUp => self.name.focus_handle(cx),
            Screen::Verify | Screen::ResetCode => self.otp.focus_handle(cx),
            Screen::ResetPassword => self.password.focus_handle(cx),
            Screen::SignIn | Screen::Forgot => self.email.focus_handle(cx),
        };
        window.focus(&focus, cx);
        cx.notify();
    }

    fn set_shown(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show_password = shown;
        for f in [self.password.clone(), self.confirm.clone()] {
            f.update(cx, |f, cx| f.set_masked(!shown, window, cx));
        }
    }

    /// Seconds before "send a new code" works again.
    fn waiting(&self) -> u64 {
        self.resend_at.map_or(0, |at| {
            at.saturating_duration_since(Instant::now())
                .as_secs_f32()
                .ceil() as u64
        })
    }

    fn start_wait(&mut self, cx: &mut Context<Self>) {
        self.resend_at = Some(Instant::now() + Duration::from_secs(RESEND_WAIT));
        self._tick = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let more = this
                .update(cx, |this, cx| {
                    cx.notify();
                    this.waiting() > 0
                })
                .unwrap_or(false);
            if !more {
                break;
            }
        }));
    }

    /// Enter, the submit button, or six digits in.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let mail = self.mail(cx);
        let password = self.text(&self.password, cx);
        let confirm = self.text(&self.confirm, cx);
        let code = self.code(cx);
        let need_code = || format!("Enter the {OTP_LENGTH}-digit code.");
        let (problem, call): (Option<String>, Call) = match self.screen {
            Screen::SignIn => (
                email_problem(&mail)
                    .map(str::to_string)
                    .or_else(|| password.is_empty().then(|| "Enter your password.".into())),
                Call::SignIn(mail, password),
            ),
            Screen::SignUp => {
                let name = self.text(&self.name, cx).trim().to_string();
                (
                    name_problem(&name)
                        .or(email_problem(&mail))
                        .map(str::to_string)
                        .or_else(|| new_password_problem(&password, Some(&confirm))),
                    Call::SignUp(name, mail, password),
                )
            }
            Screen::Verify => (
                (!code_complete(&code)).then(need_code),
                Call::Verify(mail, code),
            ),
            Screen::Forgot => (email_problem(&mail).map(str::to_string), Call::Forgot(mail)),
            Screen::ResetCode => (
                (!code_complete(&code)).then(need_code),
                Call::ResetCheck(mail, code),
            ),
            Screen::ResetPassword => (
                new_password_problem(&password, Some(&confirm)),
                Call::ResetConfirm(mail, self.reset_code.clone(), password),
            ),
        };
        self.run(problem, call, window, cx);
    }

    fn resend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.waiting() > 0 {
            return;
        }
        let call = Call::Resend {
            reset: self.screen == Screen::ResetCode,
            email: self.mail(cx),
        };
        self.run(None, call, window, cx);
    }

    /// Runs one server call; a local problem stops it before it is sent.
    fn run(
        &mut self,
        problem: Option<String>,
        call: Call,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.error = problem;
        if self.error.is_some() {
            return cx.notify();
        }
        self.busy = true;
        self.notice = None;
        self.code_bad = false;
        let cloud = self.cloud.clone();
        let c = call.clone();
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result: Result<(), ApiError> = cx
                .background_spawn(async move {
                    match c {
                        Call::SignIn(e, p) => cloud.sign_in_email(&e, &p),
                        Call::SignUp(n, e, p) => cloud.sign_up_email(&n, &e, &p),
                        Call::Verify(e, o) => cloud.verify_email(&e, &o),
                        Call::Forgot(e) => cloud.client.email_reset(&e),
                        Call::ResetCheck(e, o) => cloud.client.email_reset_check(&e, &o),
                        Call::ResetConfirm(e, o, p) => cloud.reset_password(&e, &o, &p),
                        Call::Resend { reset: true, email } => cloud.client.email_reset(&email),
                        Call::Resend {
                            reset: false,
                            email,
                        } => cloud.client.email_resend(&email),
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.done(call, result, window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn done(
        &mut self,
        call: Call,
        result: Result<(), ApiError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (call, result) {
            (Call::SignIn(..) | Call::Verify(..) | Call::ResetConfirm(..), Ok(())) => {
                cx.emit(AuthGateEvent::SignedIn)
            }
            (Call::SignUp(..), Ok(())) => {
                self.go(Screen::Verify, None, None, window, cx);
                self.start_wait(cx);
            }
            (Call::Forgot(_), Ok(())) => {
                self.go(Screen::ResetCode, None, None, window, cx);
                self.start_wait(cx);
            }
            (Call::ResetCheck(_, code), Ok(())) => {
                self.reset_code = code;
                self.go(Screen::ResetPassword, None, None, window, cx);
            }
            (Call::Resend { email, .. }, Ok(())) => {
                self.start_wait(cx);
                self.clear_code(false, window, cx);
                self.notice = Some(format!("We sent a new code to {email}."));
            }
            (_, Err(e)) if e.code == "email_not_verified" => {
                // The server just emailed a code: confirming it signs in.
                self.go(
                    Screen::Verify,
                    Some("Your email isn't confirmed yet, so we sent you a new code.".into()),
                    None,
                    window,
                    cx,
                );
                self.start_wait(cx);
            }
            (_, Err(e))
                if self.screen == Screen::ResetPassword
                    && CODE_ERRORS.contains(&e.code.as_str()) =>
            {
                // The code went stale while the password was chosen: ask for it again.
                self.go(
                    Screen::ResetCode,
                    None,
                    Some(format!("{}. We can send you a new one.", e.message)),
                    window,
                    cx,
                );
            }
            (_, Err(e)) => {
                if CODE_ERRORS.contains(&e.code.as_str()) {
                    self.clear_code(true, window, cx);
                }
                self.error = Some(e.message);
            }
        }
    }

    fn sign_in_browser(&mut self, provider: &'static str, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.browser = Some(cancel.clone());
        self.busy = true;
        self.error = None;
        let cloud = self.cloud.clone();
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { cloud.sign_in_browser(provider, &cancel) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.browser = None;
                match result {
                    Ok(()) => cx.emit(AuthGateEvent::SignedIn),
                    Err(e) if e == "Sign-in canceled." => {}
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn cancel_browser(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = &self.browser {
            c.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    /// Ctrl/Cmd+V on the boxes: a pasted code fills them all.
    fn paste_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        let code = clean_code(&text);
        if code.is_empty() {
            return;
        }
        self.otp
            .update(cx, |o, cx| o.set_value(code.clone(), window, cx));
        self.code_bad = false;
        if code_complete(&code) {
            self.submit(window, cx);
        }
        cx.notify();
    }
}

impl AuthGate {
    /// The six boxes (`.otp`): filled ones on, the next one focused, all red when refused.
    fn code_boxes(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let accent = cx.global::<crate::theme::AccentColor>().0;
        let value: Vec<char> = self.code(cx).chars().collect();
        let focused = self.otp.focus_handle(cx).is_focused(window);
        let mono = crate::terminal::mono(cx);
        let cells = (0..OTP_LENGTH).map(|i| {
            let ch = value.get(i).copied();
            let here = focused && i == value.len().min(OTP_LENGTH - 1);
            div()
                .flex_1()
                .max_w(px(54.))
                .h(px(56.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.))
                .border_1()
                .font_family(mono.clone())
                .text_size(px(24.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .map(|d| {
                    if self.code_bad {
                        d.border_color(theme.danger).bg(theme.muted)
                    } else if here {
                        d.border_color(accent).bg(theme.background)
                    } else if ch.is_some() {
                        d.border_color(theme.ring).bg(theme.background)
                    } else {
                        d.border_color(theme.input).bg(theme.muted)
                    }
                })
                .when(here, |d| {
                    d.shadow(vec![BoxShadow {
                        color: accent.opacity(0.28),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(0.),
                        spread_radius: px(3.),
                        inset: false,
                    }])
                })
                .when_some(ch, |d, c| d.child(c.to_string()))
                .into_any_element()
        });
        div()
            .id("auth-otp")
            .aria_label(format!("{OTP_LENGTH}-digit code"))
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let m = &e.keystroke.modifiers;
                if e.keystroke.key == "v" && (m.control || m.platform) {
                    this.paste_code(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                OtpInput::new(&self.otp)
                    .disabled(self.busy)
                    .w_full()
                    .flex()
                    .justify_between()
                    .gap(px(8.))
                    .children(cells),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.otp.focus_handle(cx), cx);
            }))
            .into_any_element()
    }
}

impl Render for AuthGate {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let busy = self.busy;
        let screen = self.screen;
        let link_color = theme.link;
        let wide = |id: &'static str, label: String, solid: bool| {
            div()
                .id(id)
                .w_full()
                .h(px(38.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_lg()
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .a11y_button(label.clone())
                .when(solid, |d| {
                    d.bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .when(!busy, |d| d.hover(|d| d.bg(theme.primary_hover)))
                })
                .when(!solid, |d| {
                    d.border_1()
                        .border_color(theme.border)
                        .when(!busy, |d| d.hover(|d| d.bg(theme.secondary)))
                })
                .when(busy, |d| d.opacity(0.6))
                .when(!busy, |d| d.cursor_pointer())
                .child(label)
        };
        let link = |id: &'static str, text: String, enabled: bool| {
            div()
                .id(id)
                .a11y_button(text.clone())
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if enabled {
                    link_color
                } else {
                    theme.muted_foreground
                })
                .when(enabled, |d| d.cursor_pointer().hover(|d| d.underline()))
                .child(text)
        };
        let field = |label: &'static str, aside: Option<AnyElement>, input: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label)
                        .children(aside),
                )
                .child(input)
        };
        let help = |text: String| {
            div()
                .text_size(px(12.))
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let (title, submit, running) = screen.copy();
        let mail = self.mail(cx);
        let strong = |before: String, after: String| -> AnyElement {
            let full = format!("{before}{mail}{after}");
            StyledText::new(full)
                .with_highlights([(
                    before.len()..before.len() + mail.len(),
                    HighlightStyle {
                        color: Some(theme.foreground),
                        font_weight: Some(FontWeight::SEMIBOLD),
                        ..Default::default()
                    },
                )])
                .into_any_element()
        };
        let sub: AnyElement = match screen {
            Screen::SignIn => {
                "Your plan and Wraithgrid features, on every computer.".into_any_element()
            }
            Screen::SignUp => {
                "One account for Wraithgrid on all your computers.".into_any_element()
            }
            Screen::Verify => strong(
                format!("Enter the {OTP_LENGTH}-digit code we sent to "),
                ".".into(),
            ),
            Screen::Forgot => {
                format!("Enter your account's email and we'll send you a {OTP_LENGTH}-digit code.")
                    .into_any_element()
            }
            Screen::ResetCode => strong(
                format!("We sent a {OTP_LENGTH}-digit code to "),
                ". It works for 10 minutes.".into(),
            ),
            Screen::ResetPassword => format!(
                "At least {MIN_PASSWORD} characters. Your other computers will be signed out."
            )
            .into_any_element(),
        };
        // Pending: the browser sign-in waits.
        if self.browser.is_some() {
            let card = self.card(
                "Finish signing in in your browser",
                "Wraithgrid opens when you're done.".into_any_element(),
                None,
                false,
                vec![wide("auth-cancel", "Cancel".into(), false)
                    .opacity(1.)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_browser(cx)))
                    .into_any_element()],
                cx,
            );
            return self.page(card, cx);
        }
        let show = self.show_password;
        let toggle = link("auth-show", if show { "Hide" } else { "Show" }.into(), true)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.set_shown(!show, window, cx);
                cx.notify();
            }))
            .into_any_element();
        let mut body: Vec<AnyElement> = Vec::new();
        if screen == Screen::SignUp {
            body.push(
                field("Name", None, Input::new(&self.name).into_any_element()).into_any_element(),
            );
        }
        if matches!(screen, Screen::SignIn | Screen::SignUp | Screen::Forgot) {
            body.push(
                field("Email", None, Input::new(&self.email).into_any_element()).into_any_element(),
            );
        }
        if screen.code() {
            body.push(self.code_boxes(window, cx));
            let waiting = self.waiting();
            let label = if waiting > 0 {
                format!("resend code in {waiting}s")
            } else {
                "send a new code".into()
            };
            let can = !busy && waiting == 0;
            body.push(
                div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap(px(4.))
                    .child(help("Didn't get it? Check spam, or".into()).text_size(px(12.5)))
                    .child(link("auth-resend", label, can).when(can, |d| {
                        d.on_click(cx.listener(|this, _, window, cx| this.resend(window, cx)))
                    }))
                    .into_any_element(),
            );
        }
        if screen == Screen::SignIn {
            let forgot = link("auth-forgot", "Forgot password?".into(), true)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.go(Screen::Forgot, None, None, window, cx)
                }))
                .into_any_element();
            body.push(
                field(
                    "Password",
                    Some(forgot),
                    Input::new(&self.password).into_any_element(),
                )
                .into_any_element(),
            );
        }
        if matches!(screen, Screen::SignUp | Screen::ResetPassword) {
            let label = if screen == Screen::ResetPassword {
                "New password"
            } else {
                "Password"
            };
            body.push(
                field(
                    label,
                    Some(toggle),
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(Input::new(&self.password))
                        .child(help(format!("At least {MIN_PASSWORD} characters.")))
                        .into_any_element(),
                )
                .into_any_element(),
            );
            body.push(
                field(
                    "Confirm password",
                    None,
                    Input::new(&self.confirm).into_any_element(),
                )
                .into_any_element(),
            );
        }
        let msg = |id: &'static str, text: String, err: bool| {
            div()
                .id(id)
                .role(if err { Role::Alert } else { Role::Status })
                .aria_label(text.clone())
                .px(px(10.))
                .py(px(8.))
                .rounded(px(7.))
                .text_size(px(12.5))
                .when(err, |d| {
                    d.text_color(theme.danger).bg(theme.danger.opacity(0.12))
                })
                .when(!err, |d| d.bg(theme.secondary))
                .child(text)
                .into_any_element()
        };
        if let Some(n) = self.notice.clone() {
            body.push(msg("auth-notice", n, false));
        }
        if let Some(e) = self.error.clone() {
            body.push(msg("auth-error", e, true));
        }
        body.push(
            wide(
                "auth-submit",
                if busy { running } else { submit }.into(),
                true,
            )
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
            })
            .into_any_element(),
        );
        let foot = |lead: &'static str, id: &'static str, text: &'static str, to: Screen| {
            div()
                .mt(px(4.))
                .flex()
                .gap_1()
                .justify_center()
                .items_baseline()
                .text_size(px(12.5))
                .text_color(theme.muted_foreground)
                .child(lead)
                .child(link(id, text.into(), true).on_click(
                    cx.listener(move |this, _, window, cx| this.go(to, None, None, window, cx)),
                ))
                .into_any_element()
        };
        if screen == Screen::SignIn {
            let providers: Vec<&'static str> = ["google", "github"]
                .into_iter()
                .filter(|p| self.providers.iter().any(|x| x == p))
                .collect();
            if !providers.is_empty() {
                body.push(
                    div()
                        .my(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .child(div().flex_1().h(px(1.)).bg(theme.border))
                        .child("or")
                        .child(div().flex_1().h(px(1.)).bg(theme.border))
                        .into_any_element(),
                );
            }
            for p in providers {
                let (id, label) = if p == "google" {
                    ("auth-google", "Continue with Google")
                } else {
                    ("auth-github", "Continue with GitHub")
                };
                body.push(
                    wide(id, label.into(), false)
                        .when(!busy, |d| {
                            d.on_click(
                                cx.listener(move |this, _, _, cx| this.sign_in_browser(p, cx)),
                            )
                        })
                        .into_any_element(),
                );
            }
            body.push(foot(
                "New to Wraithgrid?",
                "auth-new",
                "Create an account",
                Screen::SignUp,
            ));
        }
        if screen == Screen::SignUp {
            body.push(foot(
                "Already have an account?",
                "auth-have",
                "Sign in",
                Screen::SignIn,
            ));
        }
        let card = self.card(title, sub, screen.step(), screen.back().is_some(), body, cx);
        self.page(card, cx)
    }
}

impl AuthGate {
    /// `.auth-card`: brand, Back, "Step N of 3", title, the line under it, then the form.
    fn card(
        &self,
        title: &'static str,
        sub: AnyElement,
        step: Option<u8>,
        back: bool,
        body: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let accent = cx.global::<crate::theme::AccentColor>().0;
        let line = theme.muted_foreground;
        let square = |filled: bool| {
            div()
                .size(px(7.))
                .rounded(px(2.))
                .when(filled, |d| d.bg(accent))
                .when(!filled, |d| d.border(px(1.5)).border_color(line))
        };
        // The logo: one filled square, three outlined (`Logo`).
        let logo = div()
            .size(px(18.))
            .p(px(1.))
            .flex()
            .flex_wrap()
            .gap(px(2.))
            .child(square(true))
            .child(square(false))
            .child(square(false))
            .child(square(false));
        div()
            .w(px(380.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .mb(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(logo)
                    .child("Wraithgrid"),
            )
            .when(back, |d| {
                d.child(
                    div()
                        .id("auth-back")
                        .a11y_button("Back")
                        .self_start()
                        .ml(px(-6.))
                        .mt(px(-4.))
                        .px(px(6.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .text_size(px(12.5))
                        .text_color(theme.muted_foreground)
                        .cursor_pointer()
                        .hover(|d| d.text_color(theme.foreground).bg(theme.secondary))
                        .child("← Back")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(to) = this.screen.back() {
                                this.go(to, None, None, window, cx);
                            }
                        })),
                )
            })
            .when_some(step, |d, n| {
                d.child(
                    div()
                        .mb(px(-6.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.link)
                        .child(format!("Step {n} of 3")),
                )
            })
            .child(
                div()
                    .id("auth-title")
                    .role(Role::Heading)
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .mt(px(-4.))
                    .mb(px(8.))
                    .text_size(px(13.5))
                    .line_height(px(20.))
                    .text_color(theme.muted_foreground)
                    .child(sub),
            )
            .child(div().flex().flex_col().gap(px(14.)).children(body))
            .into_any_element()
    }

    fn page(&self, card: AnyElement, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
                    .id("auth-gate")
                    .flex_1()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .pt(px(24.))
                    .px(px(20.))
                    .pb(px(64.))
                    .child(card),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        clean_code, code_complete, email_problem, name_problem, new_password_problem, Screen,
    };

    #[test]
    fn form_checks_as_in_auth_forms() {
        assert_eq!(email_problem(" "), Some("Enter your email."));
        assert_eq!(
            email_problem("mara@example"),
            Some("That email address looks incomplete.")
        );
        assert_eq!(
            email_problem("a b@c.d"),
            Some("That email address looks incomplete.")
        );
        assert_eq!(email_problem(" mara@example.com "), None);
        assert_eq!(
            new_password_problem("short", None).as_deref(),
            Some("Use at least 12 characters.")
        );
        assert_eq!(
            new_password_problem("twelve chars!", Some("twelve chars?")).as_deref(),
            Some("The passwords don't match.")
        );
        assert_eq!(
            new_password_problem("twelve chars!", Some("twelve chars!")),
            None
        );
        assert_eq!(name_problem("  "), Some("Enter your name."));
        assert_eq!(
            name_problem(&"x".repeat(101)),
            Some("Use at most 100 characters.")
        );
    }

    #[test]
    fn codes_are_six_digits() {
        assert!(code_complete("012345"));
        assert!(!code_complete("01234"));
        assert!(!code_complete("01234a"));
        assert_eq!(clean_code("123 456 7"), "123456");
        assert_eq!(clean_code("code: 98-76"), "9876");
    }

    #[test]
    fn back_and_steps() {
        assert_eq!(Screen::SignIn.back(), None);
        assert_eq!(Screen::Verify.back(), Some(Screen::SignIn));
        assert_eq!(Screen::ResetPassword.back(), Some(Screen::ResetCode));
        assert_eq!(Screen::ResetCode.step(), Some(2));
        assert_eq!(Screen::SignUp.step(), None);
    }
}

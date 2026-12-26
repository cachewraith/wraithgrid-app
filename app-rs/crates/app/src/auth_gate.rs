//! The full-window sign-in gate (`AuthGate.tsx`): until there is a Wraithgrid session the
//! window shows only this; agents keep running underneath. One task per screen: sign in;
//! create an account → confirm the email (six boxes, sent by themselves); forgot password →
//! email → code → new password. Google / GitHub open the browser; the rest happens here.

use crate::tokens::cpx;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use crate::a11y::A11y as _;
use crate::cloud::Cloud;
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
        return Some(t!("Enter your email."));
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
        .then_some(t!("That email address looks incomplete."))
}

/// For a new password: long enough, and the same twice when a confirmation is given.
pub fn new_password_problem(password: &str, confirm: Option<&str>) -> Option<String> {
    let n = password.chars().count();
    if n < MIN_PASSWORD {
        return Some(t!(
            "Use at least {MIN_PASSWORD} characters.",
            MIN_PASSWORD = MIN_PASSWORD
        ));
    }
    if n > MAX_PASSWORD {
        return Some(t!(
            "Use at most {MAX_PASSWORD} characters.",
            MAX_PASSWORD = MAX_PASSWORD
        ));
    }
    if confirm.is_some_and(|c| c != password) {
        return Some(t!("The passwords don't match.").into());
    }
    None
}

pub fn name_problem(name: &str) -> Option<&'static str> {
    let n = name.trim();
    if n.is_empty() {
        Some(t!("Enter your name."))
    } else if n.chars().count() > 100 {
        Some(t!("Use at most 100 characters."))
    } else {
        None
    }
}

pub fn code_complete(code: &str) -> bool {
    code.len() == OTP_LENGTH && code.chars().all(|c| c.is_ascii_digit())
}

/// The emailed code, one slot per box (`Digits` in `auth-forms.ts`).
pub type Digits = [Option<char>; OTP_LENGTH];

pub fn joined(digits: &Digits) -> String {
    digits.iter().flatten().collect()
}

pub fn full(digits: &Digits) -> bool {
    digits.iter().all(Option::is_some)
}

/// Typed or pasted text into the boxes from box `at` (`fillDigits`): digits only, typing over
/// a filled box replaces it; a whole code (six digits or more) always fills every box from
/// the first. Returns the boxes and the box to focus next.
pub fn fill_digits(digits: &Digits, at: usize, text: &str) -> (Digits, usize) {
    let chars: Vec<char> = text.chars().filter(char::is_ascii_digit).collect();
    let mut next = *digits;
    let at = at.min(OTP_LENGTH - 1);
    if chars.is_empty() {
        return (next, at);
    }
    if chars.len() >= OTP_LENGTH {
        for (slot, c) in next.iter_mut().zip(&chars) {
            *slot = Some(*c);
        }
        return (next, OTP_LENGTH - 1);
    }
    let mut i = at;
    for c in chars {
        if i >= OTP_LENGTH {
            break;
        }
        next[i] = Some(c);
        i += 1;
    }
    (next, i.min(OTP_LENGTH - 1))
}

/// Backspace (`eraseDigit`): clears this box, or, when it is already empty, the one before
/// (and goes there).
pub fn erase_digit(digits: &Digits, at: usize) -> (Digits, usize) {
    let mut next = *digits;
    let at = at.min(OTP_LENGTH - 1);
    if next[at].is_some() {
        next[at] = None;
        return (next, at);
    }
    let back = at.saturating_sub(1);
    next[back] = None;
    (next, back)
}

/// `otp-shake` (0.3s): 0 → −4px at 25% → +4px at 75% → 0, at `t` in 0..1.
pub fn shake_x(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    if t < 0.25 {
        -16. * t
    } else if t < 0.75 {
        -4. + 16. * (t - 0.25)
    } else {
        4. - 16. * (t - 0.75)
    }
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
            Screen::SignIn => (
                t!("Sign in to Wraithgrid"),
                t!("Sign in"),
                t!("Signing in…"),
            ),
            Screen::SignUp => (
                t!("Create your account"),
                t!("Create account"),
                t!("Creating account…"),
            ),
            Screen::Verify => (
                t!("Check your email"),
                t!("Confirm email"),
                t!("Checking code…"),
            ),
            Screen::Forgot => (
                t!("Reset your password"),
                t!("Send code"),
                t!("Sending code…"),
            ),
            Screen::ResetCode => (t!("Enter the code"), t!("Continue"), t!("Checking code…")),
            Screen::ResetPassword => (
                t!("Choose a new password"),
                t!("Save password and sign in"),
                t!("Saving…"),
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
    /// The six code boxes (`OtpInput`): their digits, the box with the caret, its focus.
    digits: Digits,
    at: usize,
    otp: FocusHandle,
    show_password: bool,
    code_bad: bool,
    /// Bumped on every refused code, so the boxes shake once each time.
    refused: u32,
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
        let email = cx.new(|cx| InputState::new(window, cx).placeholder(t!("you@example.com")));
        let password = field(true, window, cx);
        let confirm = field(true, window, cx);
        let otp = cx.focus_handle();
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
        let subs: Vec<Subscription> = [&name, &email, &password, &confirm]
            .into_iter()
            .map(|f| cx.subscribe_in(f, window, enter))
            .collect();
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
            digits: [None; OTP_LENGTH],
            at: 0,
            otp,
            show_password: false,
            code_bad: false,
            refused: 0,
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

    fn code(&self) -> String {
        joined(&self.digits)
    }

    /// Fresh boxes, the caret in the first; `bad` draws them red and shakes them once.
    fn clear_code(&mut self, bad: bool) {
        self.digits = [None; OTP_LENGTH];
        self.at = 0;
        self.code_bad = bad;
        if bad {
            self.refused += 1;
        }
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
        self.clear_code(bad);
        let focus = match next {
            Screen::SignUp => self.name.focus_handle(cx),
            Screen::Verify | Screen::ResetCode => self.otp.clone(),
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
        let code = self.code();
        let need_code = || {
            t!(
                "Enter the {OTP_LENGTH}-digit code.",
                OTP_LENGTH = OTP_LENGTH
            )
        };
        let (problem, call): (Option<String>, Call) = match self.screen {
            Screen::SignIn => (
                email_problem(&mail).map(str::to_string).or_else(|| {
                    password
                        .is_empty()
                        .then(|| t!("Enter your password.").into())
                }),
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
                self.clear_code(false);
                window.focus(&self.otp, cx);
                self.notice = Some(t!("We sent a new code to {email}.", email = email));
            }
            (_, Err(e)) if e.code == "email_not_verified" => {
                // The server just emailed a code: confirming it signs in.
                self.go(
                    Screen::Verify,
                    Some(t!("Your email isn't confirmed yet, so we sent you a new code.").into()),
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
                    Some(t!("{e}. We can send you a new one.", e = e.message)),
                    window,
                    cx,
                );
            }
            (_, Err(e)) => {
                if CODE_ERRORS.contains(&e.code.as_str()) {
                    self.clear_code(true);
                    window.focus(&self.otp, cx);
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
                    Err(e) if e == t!("Sign-in canceled.") => {}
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

    /// New boxes from typing, Backspace or a paste: the caret moves, a red code turns
    /// normal, and filling the last empty box sends the code (`onComplete`).
    fn apply_code(
        &mut self,
        (digits, at): (Digits, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_full = full(&self.digits);
        if digits != self.digits {
            self.code_bad = false;
            self.error = None;
        }
        self.digits = digits;
        self.at = at;
        cx.notify();
        if !was_full && full(&self.digits) {
            self.submit(window, cx);
        }
    }

    /// Keys on the boxes (`OtpInput` `onKey`): digits fill from the caret, Backspace clears
    /// in place, ←/→ (and Home/End) move, Ctrl/Cmd+V pastes, Enter sends.
    fn code_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let k = &e.keystroke;
        let m = &k.modifiers;
        let last = OTP_LENGTH - 1;
        let handled = match k.key.as_str() {
            "v" if m.control || m.platform => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    let next = fill_digits(&self.digits, self.at, &text);
                    self.apply_code(next, window, cx);
                }
                true
            }
            _ if m.control || m.platform || m.alt => false,
            "backspace" => {
                let next = erase_digit(&self.digits, self.at);
                self.apply_code(next, window, cx);
                true
            }
            "delete" => {
                let mut next = self.digits;
                next[self.at] = None;
                self.apply_code((next, self.at), window, cx);
                true
            }
            "left" | "right" | "home" | "end" => {
                self.at = match k.key.as_str() {
                    "left" => self.at.saturating_sub(1),
                    "right" => (self.at + 1).min(last),
                    "home" => 0,
                    _ => last,
                };
                cx.notify();
                true
            }
            "enter" => {
                self.submit(window, cx);
                true
            }
            key => {
                let typed = k.key_char.as_deref().unwrap_or(key);
                let digit = typed.chars().count() == 1 && typed.chars().all(|c| c.is_ascii_digit());
                if digit {
                    let next = fill_digits(&self.digits, self.at, typed);
                    self.apply_code(next, window, cx);
                }
                digit
            }
        };
        if handled {
            window.prevent_default();
            cx.stop_propagation();
        }
    }
}

impl AuthGate {
    /// The six boxes (`.otp`): filled ones on, the caret's box ringed, any box takes a click,
    /// all red and shaken once when the code is refused, dimmed and still while busy.
    fn code_boxes(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let accent = cx.global::<crate::theme::AccentColor>().0;
        let focused = self.otp.is_focused(window);
        let busy = self.busy;
        let mono = crate::terminal::mono(cx);
        let cells = (0..OTP_LENGTH).map(|i| {
            let ch = self.digits[i];
            let here = focused && !busy && i == self.at;
            div()
                .id(("auth-otp-digit", i))
                .role(Role::TextInput)
                .aria_label(t!(
                    "Digit {i} of {OTP_LENGTH}",
                    i = i + 1,
                    OTP_LENGTH = OTP_LENGTH
                ))
                .flex_1()
                .max_w(cpx(54.))
                .h(cpx(56.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::tokens::r3())
                .border_1()
                .font_family(mono.clone())
                .text_size(cpx(24.))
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
                        spread_radius: cpx(3.),
                        inset: false,
                    }])
                })
                .when(!busy, |d| {
                    d.cursor_text().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.at = i;
                            window.focus(&this.otp, cx);
                            cx.notify();
                        }),
                    )
                })
                .when_some(ch, |d, c| d.child(c.to_string()))
                .into_any_element()
        });
        let row = div()
            .id("auth-otp")
            .role(Role::Group)
            .aria_label(t!("{n}-digit code", n = OTP_LENGTH))
            .track_focus(&self.otp)
            .on_key_down(cx.listener(Self::code_key))
            .w_full()
            .flex()
            .justify_between()
            .gap(cpx(8.))
            .when(busy, |d| d.opacity(0.6))
            .children(cells);
        if self.code_bad && self.refused > 0 {
            crate::motion::animate(
                row,
                ("auth-otp-shake", self.refused as usize),
                300,
                |t| t,
                |d, t| d.relative().left(px(shake_x(t))),
            )
        } else {
            row.into_any_element()
        }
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
                .h(cpx(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::tokens::r2())
                .text_size(cpx(13.))
                .font_weight(FontWeight::MEDIUM)
                .a11y_button(label.clone())
                .when(solid, |d| {
                    d.bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .when(!busy, |d| {
                            d.child(crate::motion::glow(
                                None,
                                theme.primary_hover,
                                crate::tokens::r2(),
                            ))
                        })
                })
                .when(!solid, |d| {
                    d.border_1().border_color(theme.border).when(!busy, |d| {
                        d.child(crate::motion::glow(
                            None,
                            theme.secondary,
                            crate::tokens::r2(),
                        ))
                    })
                })
                .when(busy, |d| d.opacity(0.6))
                .when(!busy, |d| d.cursor_pointer())
                .child(label)
        };
        let link = |id: &'static str, text: String, enabled: bool| {
            div()
                .id(id)
                .a11y_button(text.clone())
                .text_size(cpx(13.))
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
                .gap(cpx(6.))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .text_size(cpx(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label)
                        .children(aside),
                )
                .child(input)
        };
        let help = |text: String| {
            div()
                .text_size(cpx(12.))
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
                t!("Your plan and Wraithgrid features, on every computer.").into_any_element()
            }
            Screen::SignUp => {
                t!("One account for Wraithgrid on all your computers.").into_any_element()
            }
            Screen::Verify => strong(
                format!(
                    "{} ",
                    t!(
                        "Enter the {OTP_LENGTH}-digit code we sent to",
                        OTP_LENGTH = OTP_LENGTH
                    )
                ),
                ".".into(),
            ),
            Screen::Forgot => t!(
                "Enter your account's email and we'll send you a {OTP_LENGTH}-digit code.",
                OTP_LENGTH = OTP_LENGTH
            )
            .into_any_element(),
            Screen::ResetCode => strong(
                format!(
                    "{} ",
                    t!(
                        "We sent a {OTP_LENGTH}-digit code to",
                        OTP_LENGTH = OTP_LENGTH
                    )
                ),
                format!(". {}", t!("It works for 10 minutes.")),
            ),
            Screen::ResetPassword => t!(
                "At least {MIN_PASSWORD} characters. Your other computers will be signed out.",
                MIN_PASSWORD = MIN_PASSWORD
            )
            .into_any_element(),
        };
        // Pending: the browser sign-in waits.
        if self.browser.is_some() {
            let card = self.card(
                t!("Finish signing in in your browser"),
                t!("Wraithgrid opens when you're done.").into_any_element(),
                None,
                false,
                vec![wide("auth-cancel", t!("Cancel").into(), false)
                    .opacity(1.)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_browser(cx)))
                    .into_any_element()],
                cx,
            );
            return self.page(card, cx);
        }
        let show = self.show_password;
        let toggle = link(
            "auth-show",
            if show { t!("Hide") } else { t!("Show") }.into(),
            true,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.set_shown(!show, window, cx);
            cx.notify();
        }))
        .into_any_element();
        let mut body: Vec<AnyElement> = Vec::new();
        if screen == Screen::SignUp {
            body.push(
                field(
                    t!("Name"),
                    None,
                    crate::page::soft(Input::new(&self.name), cx)
                        .h(cpx(36.))
                        .into_any_element(),
                )
                .into_any_element(),
            );
        }
        if matches!(screen, Screen::SignIn | Screen::SignUp | Screen::Forgot) {
            body.push(
                field(
                    t!("Email"),
                    None,
                    crate::page::soft(Input::new(&self.email), cx)
                        .h(cpx(36.))
                        .into_any_element(),
                )
                .into_any_element(),
            );
        }
        if screen.code() {
            body.push(self.code_boxes(window, cx));
            let waiting = self.waiting();
            let label = if waiting > 0 {
                t!("resend code in {waiting}s", waiting = waiting)
            } else {
                t!("send a new code").into()
            };
            let can = !busy && waiting == 0;
            body.push(
                div()
                    .flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap(cpx(4.))
                    .child(help(t!("Didn't get it? Check spam, or").into()).text_size(cpx(13.)))
                    .child(link("auth-resend", label, can).when(can, |d| {
                        d.on_click(cx.listener(|this, _, window, cx| this.resend(window, cx)))
                    }))
                    .into_any_element(),
            );
        }
        if screen == Screen::SignIn {
            let forgot = link("auth-forgot", t!("Forgot password?").into(), true)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.go(Screen::Forgot, None, None, window, cx)
                }))
                .into_any_element();
            body.push(
                field(
                    t!("Password"),
                    Some(forgot),
                    crate::page::soft(Input::new(&self.password), cx)
                        .h(cpx(36.))
                        .into_any_element(),
                )
                .into_any_element(),
            );
        }
        if matches!(screen, Screen::SignUp | Screen::ResetPassword) {
            let label = if screen == Screen::ResetPassword {
                t!("New password")
            } else {
                t!("Password")
            };
            body.push(
                field(
                    label,
                    Some(toggle),
                    div()
                        .flex()
                        .flex_col()
                        .gap(cpx(6.))
                        .child(crate::page::soft(Input::new(&self.password), cx).h(cpx(36.)))
                        .child(help(t!(
                            "At least {MIN_PASSWORD} characters.",
                            MIN_PASSWORD = MIN_PASSWORD
                        )))
                        .into_any_element(),
                )
                .into_any_element(),
            );
            body.push(
                field(
                    t!("Confirm password"),
                    None,
                    crate::page::soft(Input::new(&self.confirm), cx)
                        .h(cpx(36.))
                        .into_any_element(),
                )
                .into_any_element(),
            );
        }
        let msg = |id: &'static str, text: String, err: bool| {
            div()
                .id(id)
                .role(if err { Role::Alert } else { Role::Status })
                .aria_label(text.clone())
                .px(cpx(10.))
                .py(cpx(8.))
                .rounded(crate::tokens::r2())
                .text_size(cpx(13.))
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
                .mt(cpx(4.))
                .flex()
                .gap_1()
                .justify_center()
                .items_baseline()
                .text_size(cpx(13.))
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
                        .my(cpx(4.))
                        .flex()
                        .items_center()
                        .gap(cpx(10.))
                        .text_size(cpx(12.))
                        .text_color(theme.muted_foreground)
                        .child(div().flex_1().h(px(1.)).bg(theme.border))
                        .child(t!("or"))
                        .child(div().flex_1().h(px(1.)).bg(theme.border))
                        .into_any_element(),
                );
            }
            for p in providers {
                let (id, label) = if p == "google" {
                    ("auth-google", t!("Continue with Google"))
                } else {
                    ("auth-github", t!("Continue with GitHub"))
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
                t!("New to Wraithgrid?"),
                "auth-new",
                t!("Create an account"),
                Screen::SignUp,
            ));
        }
        if screen == Screen::SignUp {
            body.push(foot(
                t!("Already have an account?"),
                "auth-have",
                t!("Sign in"),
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
                .size(cpx(7.))
                .rounded(cpx(2.))
                .when(filled, |d| d.bg(accent))
                .when(!filled, |d| d.border(px(1.5)).border_color(line))
        };
        // The logo: one filled square, three outlined (`Logo`).
        let logo = div()
            .size(cpx(18.))
            .p(px(1.))
            .flex()
            .flex_wrap()
            .gap(cpx(2.))
            .child(square(true))
            .child(square(false))
            .child(square(false))
            .child(square(false));
        div()
            .w(cpx(380.))
            .max_w(relative(0.94))
            .flex()
            .flex_col()
            .gap(cpx(12.))
            .child(
                div()
                    .mb(cpx(12.))
                    .flex()
                    .items_center()
                    .gap(cpx(8.))
                    .text_size(cpx(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(logo)
                    .child("Wraithgrid"),
            )
            .when(back, |d| {
                d.child(
                    div()
                        .id("auth-back")
                        .a11y_button(t!("Back"))
                        .self_start()
                        .ml(cpx(-6.))
                        .mt(cpx(-4.))
                        .px(cpx(6.))
                        .py(cpx(4.))
                        .rounded(crate::tokens::r2())
                        .text_size(cpx(13.))
                        .text_color(theme.muted_foreground)
                        .cursor_pointer()
                        .child(crate::motion::glow(
                            None,
                            theme.secondary,
                            crate::tokens::r2(),
                        ))
                        .hover(|d| d.text_color(theme.foreground))
                        .child(t!("← Back"))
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
                        .mb(cpx(-6.))
                        .text_size(cpx(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.link)
                        .child(t!("Step {n} of 3", n = n)),
                )
            })
            .child(
                div()
                    .id("auth-title")
                    .role(Role::Heading)
                    .text_size(cpx(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .mt(cpx(-4.))
                    .mb(cpx(8.))
                    .text_size(cpx(13.))
                    .line_height(cpx(20.))
                    .text_color(theme.muted_foreground)
                    .child(sub),
            )
            .child(div().flex().flex_col().gap(cpx(12.)).children(body))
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
                    .pt(cpx(24.))
                    .px(cpx(20.))
                    .pb(cpx(64.))
                    .child(card),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        code_complete, email_problem, erase_digit, fill_digits, full, joined, name_problem,
        new_password_problem, shake_x, Digits, Screen, OTP_LENGTH,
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
    }

    /// "12_4__" → boxes, `_` empty.
    fn boxes(s: &str) -> Digits {
        let mut d = [None; OTP_LENGTH];
        for (i, c) in s.chars().enumerate() {
            d[i] = (c != '_').then_some(c);
        }
        d
    }

    #[test]
    fn typing_and_pasting_fill_from_the_caret() {
        // A digit goes into the caret's box and the caret moves on; over a filled box it
        // replaces the digit.
        assert_eq!(fill_digits(&boxes("______"), 0, "4"), (boxes("4_____"), 1));
        assert_eq!(fill_digits(&boxes("123456"), 2, "9"), (boxes("129456"), 3));
        // Clicked into the fourth box first: typing starts there.
        assert_eq!(fill_digits(&boxes("______"), 3, "7"), (boxes("___7__"), 4));
        // The last box keeps the caret.
        assert_eq!(fill_digits(&boxes("12345_"), 5, "6"), (boxes("123456"), 5));
        // Part of a code pastes from the caret; non-digits are dropped.
        assert_eq!(
            fill_digits(&boxes("1_____"), 1, "2-3"),
            (boxes("123___"), 3)
        );
        // A whole code fills every box from the first, wherever the caret is.
        assert_eq!(
            fill_digits(&boxes("9_____"), 4, "code: 123 456 7"),
            (boxes("123456"), 5)
        );
        // Letters change nothing.
        assert_eq!(fill_digits(&boxes("1_____"), 1, "x"), (boxes("1_____"), 1));
        assert_eq!(joined(&boxes("12_4__")), "124");
        assert!(full(&boxes("123456")) && !full(&boxes("12345_")));
    }

    #[test]
    fn backspace_clears_in_place_then_steps_back() {
        assert_eq!(erase_digit(&boxes("123456"), 2), (boxes("12_456"), 2));
        assert_eq!(erase_digit(&boxes("12_456"), 2), (boxes("1__456"), 1));
        assert_eq!(erase_digit(&boxes("______"), 0), (boxes("______"), 0));
    }

    #[test]
    fn a_refused_code_shakes_left_right_and_back() {
        assert_eq!(shake_x(0.), 0.);
        assert_eq!(shake_x(0.25), -4.);
        assert_eq!(shake_x(0.75), 4.);
        assert_eq!(shake_x(1.), 0.);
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

//! The full-window sign-in gate (`AuthGate.tsx`): until there is a Beekumi session the
//! window shows only this; agents keep running underneath. One task per screen: sign in;
//! create an account → confirm the email (six boxes, sent by themselves); forgot password →
//! email → code → new password. Google / GitHub open the browser; the rest happens here.
//! The form is on the left; beside it, or over it in a narrow window, is the bee (`bee.rs`).

mod bee;

use crate::tokens::cpx;
use beekumi_i18n::t;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::a11y::A11y as _;
use crate::cloud::Cloud;
use crate::page::pal;
use bee::{Bee, Mood};
use beekumi_cloud::ApiError;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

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
            Screen::SignIn => (t!("Sign in to Beekumi"), t!("Sign in"), t!("Signing in…")),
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

    /// How far in it is: a deeper screen comes in from the right, a shallower from the left.
    fn depth(self) -> u8 {
        match self {
            Screen::SignIn => 0,
            Screen::SignUp | Screen::Forgot => 1,
            Screen::Verify | Screen::ResetCode => 2,
            Screen::ResetPassword => 3,
        }
    }
}

/// What a problem is about: it is said under that field, or over the button.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Spot {
    Name,
    Email,
    Password,
    Confirm,
    Form,
}

/// The first problem of a new password and its repetition, and which of the two has it.
fn new_password_spot(password: &str, confirm: &str) -> Option<(Spot, String)> {
    new_password_problem(password, None)
        .map(|p| (Spot::Password, p))
        .or_else(|| new_password_problem(password, Some(confirm)).map(|p| (Spot::Confirm, p)))
}

/// From this window width on, the comb is beside the form.
const WIDE: f32 = 900.;
/// The form's width, and the height of its fields and buttons.
const FORM: f32 = 348.;
const TALL: f32 = 42.;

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
    error: Option<(Spot, String)>,
    /// Bumped with every error, so each comes in anew.
    errors: usize,
    notice: Option<String>,
    /// Another code may be asked for from then.
    resend_at: Option<Instant>,
    providers: Vec<String>,
    /// The browser sign-in waiting: its cancel flag.
    browser: Option<Arc<AtomicBool>>,
    bee: Bee,
    /// Screens gone through, and whether the last step went in or back (its slide).
    turns: usize,
    forward: bool,
    _subs: Vec<Subscription>,
    _task: Option<Task<()>>,
    _tick: Option<Task<()>>,
    _providers: Task<()>,
    _beat: Task<()>,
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
                InputEvent::Change => {
                    this.bee.typed();
                    if !this.busy {
                        this.error = None;
                    }
                    cx.notify();
                }
                // The label and the fill say which field has the keyboard.
                InputEvent::Focus | InputEvent::Blur => cx.notify(),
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
        // The bee's blinking, only while someone can see it.
        let beat = cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(bee::BEAT).await;
            let alive = this.update_in(cx, |this, window, cx| {
                if window.is_window_active() && this.bee.beat(this.busy) {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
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
            errors: 0,
            notice: None,
            resend_at: None,
            providers: Vec::new(),
            browser: None,
            bee: Bee::new(),
            turns: 0,
            forward: true,
            _subs: subs,
            _task: None,
            _tick: None,
            _providers: providers,
            _beat: beat,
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
        self.forward = next.depth() >= self.screen.depth();
        self.turns += 1;
        self.screen = next;
        self.notice = notice;
        let bad = error.is_some();
        self.error = None;
        if let Some(e) = error {
            self.refuse(Spot::Form, e);
        }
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

    /// Says what is wrong, and the bee shakes its head.
    fn refuse(&mut self, spot: Spot, error: String) {
        self.error = Some((spot, error));
        self.errors += 1;
        self.bee.shake();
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
        let email = email_problem(&mail).map(|p| (Spot::Email, p.to_string()));
        let digits =
            (self.screen.code() && !code_complete(&code)).then(|| (Spot::Form, need_code()));
        let (problem, call): (Option<(Spot, String)>, Call) = match self.screen {
            Screen::SignIn => (
                email.or_else(|| {
                    password
                        .is_empty()
                        .then(|| (Spot::Password, t!("Enter your password.").into()))
                }),
                Call::SignIn(mail, password),
            ),
            Screen::SignUp => {
                let name = self.text(&self.name, cx).trim().to_string();
                (
                    name_problem(&name)
                        .map(|p| (Spot::Name, p.to_string()))
                        .or(email)
                        .or_else(|| new_password_spot(&password, &confirm)),
                    Call::SignUp(name, mail, password),
                )
            }
            Screen::Verify => (digits, Call::Verify(mail, code)),
            Screen::Forgot => (email, Call::Forgot(mail)),
            Screen::ResetCode => (digits, Call::ResetCheck(mail, code)),
            Screen::ResetPassword => (
                new_password_spot(&password, &confirm),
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
        problem: Option<(Spot, String)>,
        call: Call,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        if let Some((spot, problem)) = problem {
            self.refuse(spot, problem);
            let at = match spot {
                Spot::Name => Some(&self.name),
                Spot::Email => Some(&self.email),
                Spot::Password => Some(&self.password),
                Spot::Confirm => Some(&self.confirm),
                Spot::Form => None,
            };
            if let Some(f) = at {
                window.focus(&f.focus_handle(cx), cx);
            }
            return cx.notify();
        }
        self.busy = true;
        self.bee.ring(1.);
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
                self.refuse(Spot::Form, e.message);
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
                    Err(e) => this.refuse(Spot::Form, e),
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
            self.bee.typed();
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

/// Google's and GitHub's marks: view box, body.
const GOOGLE: (f64, &str) = (
    48.,
    r##"<path fill="#FFC107" d="M43.611 20.083H42V20H24v8h11.303c-1.649 4.657-6.08 8-11.303 8c-6.627 0-12-5.373-12-12s5.373-12 12-12c3.059 0 5.842 1.154 7.961 3.039l5.657-5.657C34.046 6.053 29.268 4 24 4C12.955 4 4 12.955 4 24s8.955 20 20 20s20-8.955 20-20c0-1.341-.138-2.65-.389-3.917"/><path fill="#FF3D00" d="m6.306 14.691l6.571 4.819C14.655 15.108 18.961 12 24 12c3.059 0 5.842 1.154 7.961 3.039l5.657-5.657C34.046 6.053 29.268 4 24 4C16.318 4 9.656 8.337 6.306 14.691"/><path fill="#4CAF50" d="M24 44c5.166 0 9.86-1.977 13.409-5.192l-6.19-5.238A11.9 11.9 0 0 1 24 36c-5.202 0-9.619-3.317-11.283-7.946l-6.522 5.025C9.505 39.556 16.227 44 24 44"/><path fill="#1976D2" d="M43.611 20.083H42V20H24v8h11.303a12.04 12.04 0 0 1-4.087 5.571l.003-.002l6.19 5.238C36.971 39.205 44 34 44 24c0-1.341-.138-2.65-.389-3.917"/>"##,
);
const GITHUB: (f64, &str) = (
    24.,
    r##"<path fill="currentColor" d="M12 .297c-6.63 0-12 5.373-12 12 0 5.303 3.438 9.8 8.205 11.385.6.113.82-.258.82-.577 0-.285-.01-1.04-.015-2.04-3.338.724-4.042-1.61-4.042-1.61C4.422 18.07 3.633 17.7 3.633 17.7c-1.087-.744.084-.729.084-.729 1.205.084 1.838 1.236 1.838 1.236 1.07 1.835 2.809 1.305 3.495.998.108-.776.417-1.305.76-1.605-2.665-.3-5.466-1.332-5.466-5.93 0-1.31.465-2.38 1.235-3.22-.135-.303-.54-1.523.105-3.176 0 0 1.005-.322 3.3 1.23.96-.267 1.98-.399 3-.405 1.02.006 2.04.138 3 .405 2.28-1.552 3.285-1.23 3.285-1.23.645 1.653.24 2.873.12 3.176.765.84 1.23 1.91 1.23 3.22 0 4.61-2.805 5.625-5.475 5.92.42.36.81 1.096.81 2.22 0 1.606-.015 2.896-.015 3.286 0 .315.21.69.825.57C20.565 22.092 24 17.592 24 12.297c0-6.627-5.373-12-12-12"/>"##,
);

impl AuthGate {
    /// The six boxes (`.otp`): the caret's box lit with a caret in it while empty, any box
    /// takes a click, all red and shaken once when the code is refused, dimmed while busy.
    fn code_boxes(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = pal(cx);
        let focused = self.otp.is_focused(window);
        let busy = self.busy;
        let mono = crate::terminal::mono(cx);
        let cells = (0..OTP_LENGTH).map(|i| {
            let ch = self.digits[i];
            let here = focused && !busy && i == self.at;
            let cell = div()
                .id(("auth-otp-digit", i))
                .role(Role::TextInput)
                .aria_label(t!(
                    "Digit {i} of {OTP_LENGTH}",
                    i = i + 1,
                    OTP_LENGTH = OTP_LENGTH
                ))
                .flex_1()
                .h(cpx(56.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::tokens::r3())
                .font_family(mono.clone())
                .text_size(cpx(22.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.tx)
                .when(!busy, |d| {
                    d.cursor_text().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.at = i;
                            window.focus(&this.otp, cx);
                            cx.notify();
                        }),
                    )
                });
            let (rest, lit) = if self.code_bad {
                (p.err.opacity(0.12), p.err.opacity(0.18))
            } else {
                (p.fill, p.tx.opacity(0.14))
            };
            crate::motion::fill_fade(cell, format!("auth-otp-{i}"), here, Some(rest), lit)
                .when_some(ch, |d, c| {
                    d.child(crate::motion::rise_in(
                        c.to_string(),
                        ("auth-otp-in", i * 10 + c.to_digit(10).unwrap_or(0) as usize),
                        140,
                        6.,
                    ))
                })
                .when(here && ch.is_none(), |d| {
                    d.child(crate::motion::looping(
                        div().w(cpx(1.5)).h(cpx(22.)).bg(p.tx),
                        ("auth-otp-caret", i),
                        1060,
                        0.,
                        |t| t,
                        |d, t| d.opacity(if t < 0.5 { 1. } else { 0. }),
                    ))
                })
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

    /// Words that take a click: quiet, lit and underlined under the pointer.
    fn link(id: &'static str, text: String, strong: bool, on: bool, cx: &App) -> Stateful<Div> {
        let p = pal(cx);
        div()
            .id(id)
            .a11y_button(text.clone())
            .rounded(crate::tokens::r1())
            .text_size(cpx(13.))
            .when(strong, |d| d.font_weight(FontWeight::MEDIUM))
            .text_color(if strong && on { p.tx } else { p.mu })
            .when(on, |d| {
                d.cursor_pointer()
                    .tab_ring(cx.theme().ring)
                    .hover(move |d| d.text_color(p.tx).underline())
            })
            .child(text)
    }

    /// A full-width button: the solid one, or a quiet fill.
    fn wide(
        id: &'static str,
        label: &'static str,
        solid: bool,
        on: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let p = pal(cx);
        let r3 = crate::tokens::r3();
        let (rest, lit, ink) = if solid {
            (p.solid, p.solid_hover, p.on_solid)
        } else {
            (p.fill, p.fill2, p.tx)
        };
        div()
            .id(id)
            .a11y_button(label)
            .w_full()
            .h(cpx(TALL))
            .flex()
            .items_center()
            .justify_center()
            .gap(cpx(9.))
            .rounded(r3)
            .text_size(cpx(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink)
            .when(on, |d| {
                d.cursor_pointer()
                    .tab_ring(cx.theme().ring)
                    .active(|s| s.opacity(0.85))
                    .child(crate::motion::glow(Some(rest), lit, r3))
            })
            .when(!on, |d| d.bg(rest))
    }

    /// The words of a problem, risen in once per problem.
    fn problem(&self, text: &str, cx: &App) -> AnyElement {
        let p = pal(cx);
        let row = div()
            .id("auth-error")
            .role(Role::Alert)
            .aria_label(text.to_string())
            .flex()
            .items_start()
            .gap(cpx(6.))
            .text_size(cpx(12.5))
            .line_height(cpx(18.))
            .text_color(crate::page::danger_text(p))
            .child(
                crate::icons::named_or_blank("Error", cpx(14.), crate::page::danger_text(p))
                    .mt(cpx(2.)),
            )
            .child(div().flex_1().min_w(px(0.)).child(text.to_string()));
        crate::motion::rise_in(row, ("auth-error-in", self.errors), 200, -4.)
    }

    /// A label over its field, and the field's problem under it.
    fn field(
        &self,
        spot: Spot,
        label: &'static str,
        end: Option<AnyElement>,
        window: &Window,
        cx: &App,
    ) -> Div {
        let p = pal(cx);
        let (id, state) = match spot {
            Spot::Name => ("auth-name", &self.name),
            Spot::Password => ("auth-password", &self.password),
            Spot::Confirm => ("auth-confirm", &self.confirm),
            Spot::Email | Spot::Form => ("auth-email", &self.email),
        };
        let focused = state.focus_handle(cx).is_focused(window);
        let error = self.error.as_ref().filter(|(at, _)| *at == spot);
        let (rest, lit) = if error.is_some() {
            (p.err.opacity(0.12), p.err.opacity(0.18))
        } else {
            (p.fill, p.tx.opacity(0.11))
        };
        let boxed = div()
            .id(id)
            .w_full()
            .h(cpx(TALL))
            .pr(cpx(if end.is_some() { 7. } else { 0. }))
            .flex()
            .items_center()
            .rounded(crate::tokens::r3())
            .cursor_text();
        div()
            .flex()
            .flex_col()
            .gap(cpx(7.))
            .child(
                div()
                    .text_size(cpx(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if focused { p.tx } else { p.mu })
                    .child(label),
            )
            .child(
                crate::motion::fill_fade(boxed, id, focused, Some(rest), lit)
                    .child(
                        div().flex_1().min_w(px(0.)).child(
                            Input::new(state)
                                .appearance(false)
                                .h(cpx(TALL))
                                .px(cpx(14.))
                                .text_size(cpx(14.)),
                        ),
                    )
                    .children(end),
            )
            .children(error.map(|(_, e)| self.problem(e, cx)))
    }

    /// The eye at the end of a password: shows what was typed, or hides it.
    fn eye(&self, cx: &mut Context<Self>) -> AnyElement {
        let show = self.show_password;
        crate::page::icon_shape(
            "auth-show",
            if show { t!("Hide") } else { t!("Show") },
            Some(if show { "EyeOff" } else { "Eye" }),
            30.,
            true,
            cx,
        )
        // The caret stays in the field.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(cx.listener(move |this, _, window, cx| {
            this.set_shown(!show, window, cx);
            cx.notify();
        }))
        .into_any_element()
    }

    /// The rule for a new password: one tick per character it still needs.
    fn ticks(&self, cx: &App) -> Div {
        let p = pal(cx);
        let n = self.text(&self.password, cx).chars().count();
        let done = n >= MIN_PASSWORD;
        let ink = if done { p.ok } else { p.tx };
        let ticks = (0..MIN_PASSWORD).map(|i| {
            crate::motion::fill_fade(
                div()
                    .id(("auth-tick", i))
                    .flex_1()
                    .h(cpx(3.))
                    .rounded_full(),
                format!("auth-tick-{i}"),
                i < n,
                Some(p.fill2),
                ink,
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(cpx(7.))
            .child(div().flex().gap(cpx(4.)).children(ticks))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(cpx(5.))
                    .text_size(cpx(12.))
                    .text_color(p.mu)
                    .when(done, |d| {
                        d.child(crate::icons::named_or_blank("Check", cpx(13.), p.ok))
                    })
                    .child(t!(
                        "At least {MIN_PASSWORD} characters.",
                        MIN_PASSWORD = MIN_PASSWORD
                    )),
            )
    }

    /// Google and GitHub, side by side, under an "or".
    fn providers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = pal(cx);
        let found: Vec<&'static str> = ["google", "github"]
            .into_iter()
            .filter(|p| self.providers.iter().any(|x| x == p))
            .collect();
        if found.is_empty() {
            return vec![];
        }
        let hair = || div().flex_1().h(px(1.)).bg(p.hair);
        let or = div()
            .flex()
            .items_center()
            .gap(cpx(12.))
            .text_size(cpx(12.))
            .text_color(p.mu)
            .child(hair())
            .child(t!("or"))
            .child(hair());
        let busy = self.busy;
        let row = div()
            .flex()
            .gap(cpx(10.))
            .children(found.into_iter().map(|p| {
                let (id, name, label, (side, body)) = if p == "google" {
                    ("auth-google", "Google", t!("Continue with Google"), GOOGLE)
                } else {
                    ("auth-github", "GitHub", t!("Continue with GitHub"), GITHUB)
                };
                Self::wide(id, label, false, !busy, cx)
                    .flex_1()
                    .child(crate::settings::screen::brand_mark(
                        body, side, side, 17., cx,
                    ))
                    .child(name)
                    .when(!busy, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| this.sign_in_browser(p, cx)))
                    })
            }));
        vec![or.into_any_element(), row.into_any_element()]
    }
}

impl Render for AuthGate {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = pal(cx);
        let busy = self.busy;
        let screen = self.screen;
        // Pending: the browser sign-in waits.
        if self.browser.is_some() {
            let body = vec![Self::wide("auth-cancel", t!("Cancel"), false, true, cx)
                .child(t!("Cancel"))
                .on_click(cx.listener(|this, _, _, cx| this.cancel_browser(cx)))
                .into_any_element()];
            let form = self.form(
                t!("Finish signing in in your browser"),
                t!("Beekumi opens when you're done.").into_any_element(),
                None,
                false,
                body,
                cx,
            );
            return self.page(form, window, cx);
        }
        let (title, submit, running) = screen.copy();
        let mail = self.mail(cx);
        let strong = |before: String, after: String| -> AnyElement {
            let full = format!("{before}{mail}{after}");
            StyledText::new(full)
                .with_highlights([(
                    before.len()..before.len() + mail.len(),
                    HighlightStyle {
                        color: Some(p.tx),
                        font_weight: Some(FontWeight::MEDIUM),
                        ..Default::default()
                    },
                )])
                .into_any_element()
        };
        let sub: AnyElement = match screen {
            Screen::SignIn => t!("Free and open source, on all your computers.").into_any_element(),
            Screen::SignUp => {
                t!("One account for Beekumi on all your computers.").into_any_element()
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
        let mut body: Vec<AnyElement> = Vec::new();
        if screen == Screen::SignUp {
            body.push(
                self.field(Spot::Name, t!("Name"), None, window, cx)
                    .into_any_element(),
            );
        }
        if matches!(screen, Screen::SignIn | Screen::SignUp | Screen::Forgot) {
            body.push(
                self.field(Spot::Email, t!("Email"), None, window, cx)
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
                    .text_size(cpx(13.))
                    .text_color(p.mu)
                    .child(t!("Didn't get it? Check spam, or"))
                    .child(
                        Self::link("auth-resend", label, true, can, cx).when(can, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| this.resend(window, cx)))
                        }),
                    )
                    .into_any_element(),
            );
        }
        if screen == Screen::SignIn {
            let eye = self.eye(cx);
            let forgot = Self::link(
                "auth-forgot",
                t!("Forgot password?").into(),
                false,
                true,
                cx,
            )
            .self_start()
            .on_click(
                cx.listener(|this, _, window, cx| this.go(Screen::Forgot, None, None, window, cx)),
            );
            body.push(
                self.field(Spot::Password, t!("Password"), Some(eye), window, cx)
                    .child(forgot)
                    .into_any_element(),
            );
        }
        if matches!(screen, Screen::SignUp | Screen::ResetPassword) {
            let label = if screen == Screen::ResetPassword {
                t!("New password")
            } else {
                t!("Password")
            };
            let eye = self.eye(cx);
            body.push(
                self.field(Spot::Password, label, Some(eye), window, cx)
                    .child(self.ticks(cx))
                    .into_any_element(),
            );
            let password = self.text(&self.password, cx);
            let same =
                new_password_problem(&password, Some(&self.text(&self.confirm, cx))).is_none();
            let check = same.then(|| {
                crate::motion::pop_in(
                    crate::icons::named_or_blank("Check", cpx(16.), p.ok).mr(cpx(7.)),
                    "auth-same",
                    200,
                )
            });
            body.push(
                self.field(Spot::Confirm, t!("Confirm password"), check, window, cx)
                    .into_any_element(),
            );
        }
        if let Some(n) = self.notice.clone() {
            body.push(
                div()
                    .id("auth-notice")
                    .role(Role::Status)
                    .aria_label(n.clone())
                    .text_size(cpx(13.))
                    .line_height(cpx(19.))
                    .child(n)
                    .into_any_element(),
            );
        }
        if let Some((Spot::Form, e)) = &self.error {
            body.push(self.problem(e, cx));
        }
        body.push(
            Self::wide(
                "auth-submit",
                if busy { running } else { submit },
                true,
                !busy,
                cx,
            )
            .mt(cpx(2.))
            .when(busy, |d| {
                d.child(crate::page::ring(
                    "auth-busy",
                    14.,
                    p.on_solid.opacity(0.25),
                    p.on_solid,
                    800,
                ))
            })
            .child(if busy { running } else { submit })
            .when(!busy, |d| {
                d.on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
            })
            .into_any_element(),
        );
        if screen == Screen::SignIn {
            body.extend(self.providers(cx));
        }
        let other = match screen {
            Screen::SignIn => Some((
                t!("New to Beekumi?"),
                "auth-new",
                t!("Create an account"),
                Screen::SignUp,
            )),
            Screen::SignUp => Some((
                t!("Already have an account?"),
                "auth-have",
                t!("Sign in"),
                Screen::SignIn,
            )),
            _ => None,
        };
        if let Some((lead, id, text, to)) = other {
            body.push(
                div()
                    .mt(cpx(6.))
                    .flex()
                    .flex_wrap()
                    .gap(cpx(5.))
                    .items_baseline()
                    .text_size(cpx(13.))
                    .text_color(p.mu)
                    .child(lead)
                    .child(Self::link(id, text.into(), true, true, cx).on_click(
                        cx.listener(move |this, _, window, cx| this.go(to, None, None, window, cx)),
                    ))
                    .into_any_element(),
            );
        }
        // Creating an account goes back by its own line at the end.
        let back = screen.back().is_some() && screen != Screen::SignUp;
        let form = self.form(title, sub, screen.step(), back, body, cx);
        self.page(form, window, cx)
    }
}

impl AuthGate {
    /// Back, the step it is at, the title and the line under it, then the fields.
    fn form(
        &self,
        title: &'static str,
        sub: AnyElement,
        step: Option<u8>,
        back: bool,
        body: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = pal(cx);
        div()
            .flex()
            .flex_col()
            .when(back, |d| {
                d.child(
                    div()
                        .id("auth-back")
                        .a11y_button(t!("Back"))
                        .self_start()
                        .mb(cpx(18.))
                        .ml(cpx(-8.))
                        .h(cpx(28.))
                        .pl(cpx(5.))
                        .pr(cpx(10.))
                        .flex()
                        .items_center()
                        .gap(cpx(4.))
                        .rounded(crate::tokens::r2())
                        .text_size(cpx(13.))
                        .text_color(p.mu)
                        .cursor_pointer()
                        .tab_ring(cx.theme().ring)
                        .child(crate::motion::glow(None, p.fill, crate::tokens::r2()))
                        .hover(move |d| d.text_color(p.tx))
                        .child(crate::icons::named_or_blank("Back", cpx(15.), p.mu))
                        .child(t!("Back"))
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
                        .mb(cpx(12.))
                        .flex()
                        .items_center()
                        .gap(cpx(4.))
                        .text_size(cpx(12.))
                        .text_color(p.mu)
                        .children((1..=3).map(|i| {
                            div().w(cpx(18.)).h(cpx(3.)).rounded_full().bg(if i <= n {
                                p.tx
                            } else {
                                p.fill2
                            })
                        }))
                        .child(div().ml(cpx(6.)).child(t!("Step {n} of 3", n = n))),
                )
            })
            .child(
                div()
                    .id("auth-title")
                    .role(Role::Heading)
                    .text_size(cpx(26.))
                    .line_height(cpx(32.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .mt(cpx(8.))
                    .mb(cpx(28.))
                    .text_size(cpx(14.))
                    .line_height(cpx(21.))
                    .text_color(p.mu)
                    .child(sub),
            )
            .child(div().flex().flex_col().gap(cpx(16.)).children(body))
    }

    /// The form on the left and the comb beside it, or the bee over the form when the window
    /// is narrow.
    fn page(&mut self, form: Div, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = pal(cx);
        let zoom = crate::tokens::zoom();
        let view = window.viewport_size();
        let (w, h) = (f32::from(view.width), f32::from(view.height));
        let wide = w >= WIDE * zoom;
        let hidden = [&self.password, &self.confirm]
            .iter()
            .any(|f| f.focus_handle(cx).is_focused(window));
        let mood = Mood {
            shut: match (hidden, self.show_password) {
                (true, false) => 1.,
                (true, true) => 0.45,
                _ => 0.,
            },
            form: if wide { (-0.7, 0.1) } else { (0., 0.7) },
        };
        let side = if wide {
            (w * 0.44).clamp(FORM * zoom + 64., 620. * zoom)
        } else {
            w
        };
        // A new screen slides in from the side it lies on; the first one rises.
        let (turns, from) = (self.turns, if self.forward { 18. } else { -18. });
        let form = crate::motion::animate(
            form,
            ("auth-turn", turns),
            260,
            crate::motion::ease_out(),
            move |d, t| {
                let off = 1. - t;
                let d = d.opacity(t).relative();
                if turns == 0 {
                    d.top(px(10. * off))
                } else {
                    d.left(px(from * off))
                }
            },
        );
        let small = (!wide).then(|| {
            let size = cpx(76.);
            let at = point(view.width / 2. - cpx(FORM / 2.), cpx(56.));
            div()
                .mb(cpx(20.))
                .ml(cpx(-10.))
                .child(self.bee.alone(size, at, mood, p.bg, cx))
        });
        let column = div()
            .id("auth-gate")
            .w(px(side))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            // Under the window's own strip.
            .pt(cpx(48.))
            .pb(cpx(40.))
            .px(cpx(24.))
            .child(
                div()
                    .my_auto()
                    .flex_none()
                    .w_full()
                    .max_w(cpx(FORM))
                    .children(small)
                    .child(form),
            );
        let ground = crate::motion::mix(p.bg, p.tx, 0.025);
        let comb = wide.then(|| {
            let area = Bounds::new(point(px(side), px(0.)), size(px(w - side), px(h)));
            div()
                .flex_1()
                .h_full()
                .min_w(px(0.))
                .bg(ground)
                .border_l_1()
                .border_color(p.hair)
                .child(self.bee.comb(area, mood, ground, cx))
        });
        div()
            .size_full()
            .flex()
            .bg(p.bg)
            .text_color(p.tx)
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                this.bee.point_at(e.position);
                cx.notify();
            }))
            .child(column)
            .children(comb)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        code_complete, email_problem, erase_digit, fill_digits, full, joined, name_problem,
        new_password_problem, new_password_spot, shake_x, Digits, Screen, Spot, OTP_LENGTH,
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
    fn a_problem_is_said_at_its_field() {
        let spot = |p: &str, c: &str| new_password_spot(p, c).map(|(s, _)| s);
        assert_eq!(spot("short", "short"), Some(Spot::Password));
        assert_eq!(spot("twelve chars!", "twelve chars?"), Some(Spot::Confirm));
        assert_eq!(spot("twelve chars!", "twelve chars!"), None);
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
        // Back always slides back.
        for s in [
            Screen::SignUp,
            Screen::Verify,
            Screen::Forgot,
            Screen::ResetCode,
            Screen::ResetPassword,
        ] {
            assert!(s.back().unwrap().depth() < s.depth());
        }
    }
}

//! The full-window sign-in gate (`AuthGate.tsx`): until there is a Wraithgrid session the
//! window shows only this; agents keep running underneath. Email and password, or Google /
//! GitHub in the browser. Creating an account and resetting a password open the web app.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::cloud::{open_url, Cloud};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Where accounts are made and passwords reset (`WRAITHGRID_APP_URL` overrides it).
fn app_url() -> String {
    std::env::var("WRAITHGRID_APP_URL")
        .ok()
        .filter(|u| u.starts_with("https://") || u.starts_with("http://localhost"))
        .unwrap_or_else(|| "https://app.wraithgrid.cachewraith.com".into())
}

pub enum AuthGateEvent {
    SignedIn,
}

pub struct AuthGate {
    cloud: Arc<Cloud>,
    email: Entity<InputState>,
    password: Entity<InputState>,
    busy: bool,
    /// The browser sign-in waiting: its cancel flag.
    browser: Option<Arc<AtomicBool>>,
    error: Option<String>,
    _subs: Vec<Subscription>,
    _task: Option<Task<()>>,
}

impl EventEmitter<AuthGateEvent> for AuthGate {}

impl AuthGate {
    pub fn new(cloud: Arc<Cloud>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("you@example.com"));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let enter = |this: &mut Self,
                     _: &Entity<InputState>,
                     e: &InputEvent,
                     _: &mut Window,
                     cx: &mut Context<Self>| {
            if let InputEvent::PressEnter { .. } = e {
                this.sign_in_email(cx);
            }
        };
        let subs = vec![
            cx.subscribe_in(&email, window, enter),
            cx.subscribe_in(&password, window, enter),
        ];
        AuthGate {
            cloud,
            email,
            password,
            busy: false,
            browser: None,
            error: None,
            _subs: subs,
            _task: None,
        }
    }

    fn sign_in_email(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let email = self.email.read(cx).value().trim().to_string();
        let password = self.password.read(cx).value().to_string();
        if email.is_empty() || password.is_empty() {
            self.error = Some("Enter your email and password.".into());
            return cx.notify();
        }
        self.busy = true;
        self.error = None;
        let cloud = self.cloud.clone();
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { cloud.sign_in_email(&email, &password) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => cx.emit(AuthGateEvent::SignedIn),
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            });
        }));
        cx.notify();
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
}

impl Render for AuthGate {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let busy = self.busy;
        let wide = |id: &'static str, label: String, solid: bool| {
            div()
                .id(id)
                .w_full()
                .h(px(40.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_lg()
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(solid, |d| {
                    d.bg(theme.foreground)
                        .text_color(theme.background)
                        .hover(|d| d.opacity(0.9))
                })
                .when(!solid, |d| {
                    d.border_1()
                        .border_color(theme.border)
                        .hover(|d| d.bg(theme.secondary))
                })
                .when(busy, |d| d.opacity(0.6))
                .child(label)
        };
        let label = |text: &'static str| {
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .child(text)
        };
        let link = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .text_color(theme.foreground)
                .underline()
                .cursor_pointer()
                .child(text)
                .on_click(|_, _, _| {
                    open_url(&app_url());
                })
        };
        let card = div()
            .w(px(380.))
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Wraithgrid"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Sign in to Wraithgrid"),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(theme.muted_foreground)
                            .child("Your plan and Wraithgrid features, on every computer."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label("Email"))
                    .child(Input::new(&self.email)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(label("Password"))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(theme.muted_foreground)
                                    .child(link("auth-forgot", "Forgot password?")),
                            ),
                    )
                    .child(Input::new(&self.password)),
            )
            .children(self.error.clone().map(|e| {
                div()
                    .id("auth-error")
                    .role(Role::Alert)
                    .aria_label(e.clone())
                    .text_size(px(13.))
                    .text_color(theme.danger)
                    .child(e)
            }))
            .children(self.browser.as_ref().map(|_| {
                div()
                    .flex()
                    .gap_2()
                    .text_size(px(13.))
                    .text_color(theme.muted_foreground)
                    .child("Finish signing in in your browser…")
                    .child(
                        div()
                            .id("auth-cancel")
                            .underline()
                            .cursor_pointer()
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_browser(cx))),
                    )
            }))
            .child(
                wide(
                    "auth-submit",
                    if busy && self.browser.is_none() {
                        "Signing in…".into()
                    } else {
                        "Sign in".into()
                    },
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.sign_in_email(cx))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child(div().flex_1().h(px(1.)).bg(theme.border))
                    .child("or")
                    .child(div().flex_1().h(px(1.)).bg(theme.border)),
            )
            .child(
                wide("auth-google", "Continue with Google".into(), false)
                    .on_click(cx.listener(|this, _, _, cx| this.sign_in_browser("google", cx))),
            )
            .child(
                wide("auth-github", "Continue with GitHub".into(), false)
                    .on_click(cx.listener(|this, _, _, cx| this.sign_in_browser("github", cx))),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(theme.muted_foreground)
                    .child("New to Wraithgrid?")
                    .child(link("auth-new", "Create an account")),
            );
        div()
            .id("auth-gate")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(card)
    }
}

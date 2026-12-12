//! The Wraithgrid account's own screens (`ProfileDialog.tsx`, `CloudAccountRow.tsx`,
//! `FeedbackDialog.tsx`, `UserAvatar.tsx`): who is signed in, Edit profile (name and photo),
//! the password, and Send feedback. Every server call runs on a background thread.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};

use crate::a11y::A11y as _;
use crate::cloud::Cloud;
use crate::dialogs::ModalFocus;

pub const MIN_PASSWORD: usize = 12;
pub const MAX_PASSWORD: usize = 128;
pub const PHOTO_FILE_MAX: u64 = 5 * 1024 * 1024;

/// The signed-in user (`User` from the server), as much of it as the screens show.
#[derive(Clone, Debug, PartialEq)]
pub struct CloudUser {
    pub name: String,
    pub email: String,
    pub image: Option<String>,
    pub plan: String,
    pub status: String,
    pub providers: Vec<String>,
}

impl CloudUser {
    pub fn from_json(v: &Value) -> Option<CloudUser> {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let email = s("email");
        let name = Some(s("name"))
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| email.clone());
        (!name.is_empty()).then(|| CloudUser {
            name,
            email,
            image: v["image"].as_str().map(String::from),
            plan: s("plan"),
            status: s("status"),
            providers: v["providers"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|p| p.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
        })
    }

    pub fn of(cloud: &Cloud) -> Option<CloudUser> {
        cloud.user().as_ref().and_then(CloudUser::from_json)
    }

    /// "Free", "Pro", "Team" (`PLAN_LABEL`).
    pub fn plan_label(&self) -> String {
        match self.plan.as_str() {
            "free" | "" => "Free".into(),
            "pro" => "Pro".into(),
            "team" => "Team".into(),
            other => {
                let mut c = other.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            }
        }
    }

    /// "Pro plan", with "· payment due" while a payment failed.
    pub fn plan_line(&self) -> String {
        format!(
            "{} plan{}",
            self.plan_label(),
            if self.status == "past_due" {
                " · payment due"
            } else {
                ""
            }
        )
    }

    /// How the account signs in: "Google, Email".
    pub fn providers_label(&self) -> String {
        let names: Vec<&str> = self
            .providers
            .iter()
            .map(|p| match p.as_str() {
                "google" => "Google",
                "github" => "GitHub",
                _ => "Email",
            })
            .collect();
        if names.is_empty() {
            "Email".into()
        } else {
            names.join(", ")
        }
    }

    /// Only email accounts have a password to change.
    pub fn has_password(&self) -> bool {
        self.providers.iter().any(|p| p == "email")
    }
}

// ---- Checks before anything reaches the server (`auth-forms.ts`, `photo-crop.ts`) ----------

pub fn name_problem(name: &str) -> Option<String> {
    let n = name.trim();
    if n.is_empty() {
        return Some("Enter your name.".into());
    }
    (n.encode_utf16().count() > 100).then(|| "Use at most 100 characters.".into())
}

/// For a new password: long enough, and the same twice.
pub fn new_password_problem(password: &str, confirm: &str) -> Option<String> {
    let n = password.encode_utf16().count();
    if n < MIN_PASSWORD {
        return Some(format!("Use at least {MIN_PASSWORD} characters."));
    }
    if n > MAX_PASSWORD {
        return Some(format!("Use at most {MAX_PASSWORD} characters."));
    }
    (confirm != password).then(|| "The passwords don't match.".into())
}

/// A picked picture: a PNG, JPEG or WebP image up to 5 MB.
pub fn photo_problem(kind: Option<&str>, size: u64) -> Option<String> {
    if kind.is_none() {
        return Some("That file is not a PNG, JPEG or WebP image.".into());
    }
    (size > PHOTO_FILE_MAX).then(|| {
        format!(
            "That image is {:.1} MB. Choose one up to 5 MB.",
            size as f64 / 1_048_576.0
        )
    })
}

fn image_format(kind: &str) -> ImageFormat {
    match kind {
        "image/jpeg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::Webp,
        _ => ImageFormat::Png,
    }
}

// ---- The picture ---------------------------------------------------------------------------

/// The user's picture, fetched once per URL (the window loads nothing else from the network).
#[derive(Default)]
struct Photo {
    url: Option<String>,
    image: Option<Arc<Image>>,
    loading: bool,
}

impl Global for Photo {}

/// The picture of `url` once it has loaded; asks for it the first time.
pub fn photo(url: Option<&str>, cx: &mut App) -> Option<Arc<Image>> {
    let url = url?;
    let p = cx.default_global::<Photo>();
    if p.url.as_deref() == Some(url) {
        return p.image.clone();
    }
    if p.loading {
        return None;
    }
    p.loading = true;
    let wanted = url.to_string();
    let task = cx
        .background_executor()
        .spawn(async move { (wanted.clone(), wraithgrid_cloud::fetch_photo(&wanted)) });
    cx.spawn(async move |cx| {
        let (url, got) = task.await;
        cx.update(|cx| {
            let p = cx.default_global::<Photo>();
            p.loading = false;
            p.url = Some(url);
            p.image =
                got.map(|(kind, bytes)| Arc::new(Image::from_bytes(image_format(kind), bytes)));
            cx.refresh_windows();
        });
    })
    .detach();
    None
}

/// The picture, or the first letter on a quiet disc (`UserAvatar`).
pub fn user_avatar(name: &str, image: Option<Arc<Image>>, size: f32, cx: &App) -> AnyElement {
    let size = rems(size / 16.0);
    match image {
        Some(i) => img(i)
            .size(size)
            .flex_none()
            .rounded_full()
            .into_any_element(),
        None => {
            let letter = name
                .chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "?".into());
            let theme = cx.theme();
            div()
                .size(size)
                .flex_none()
                .rounded_full()
                .bg(theme.foreground.opacity(0.12))
                .text_color(theme.foreground)
                .flex()
                .items_center()
                .justify_center()
                .text_size(size * 0.42)
                .font_weight(FontWeight::SEMIBOLD)
                .child(letter)
                .into_any_element()
        }
    }
}

// ---- Dialog pieces -------------------------------------------------------------------------

fn z(v: f32) -> Rems {
    rems(v / 16.0)
}

fn frame(
    id: &'static str,
    title: &'static str,
    width: f32,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let room = (window.viewport_size().height - px(114.)).max(px(160.));
    div()
        .id(id)
        .a11y_dialog(title)
        .w(z(width))
        .max_h(room)
        .overflow_y_scroll()
        .p(z(18.))
        .flex()
        .flex_col()
        .gap(z(14.))
        .rounded(z(12.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .shadow_lg()
        .text_size(z(13.5))
}

fn header(
    title: &'static str,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let theme = cx.theme().clone();
    div()
        .flex()
        .items_center()
        .child(
            div()
                .flex_1()
                .text_size(z(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div()
                .id("dialog-close")
                .a11y_button("Close (Esc)")
                .size(z(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(z(6.))
                .cursor_pointer()
                .text_color(theme.muted_foreground)
                .hover(|d| d.bg(theme.foreground.opacity(0.06)))
                .child("✕")
                .on_click(on_close),
        )
}

/// `.btn`, `.btn.pri`, `.btn.gh`.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Btn {
    Plain,
    Primary,
    Ghost,
}

pub(crate) fn btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    kind: Btn,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let label = label.into();
    let (fill, fill2) = (
        theme.foreground.opacity(0.06),
        theme.foreground.opacity(0.1),
    );
    div()
        .id(id.into())
        .a11y_button(label.clone())
        .h(z(30.))
        .px(z(13.))
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .rounded(z(6.))
        .text_size(z(13.))
        .map(|d| match kind {
            Btn::Plain => d.bg(fill),
            Btn::Primary => d.bg(theme.primary).text_color(theme.primary_foreground),
            Btn::Ghost => d.text_color(theme.muted_foreground),
        })
        .when(enabled, |d| {
            d.cursor_pointer().hover(move |d| match kind {
                Btn::Plain => d.bg(fill2),
                Btn::Primary => d.bg(theme.primary_hover),
                Btn::Ghost => d.bg(fill).text_color(theme.foreground),
            })
        })
        .when(!enabled, |d| d.opacity(0.45))
        .child(label)
}

fn field_label(text: &'static str, cx: &App) -> Div {
    div()
        .text_size(z(12.))
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

fn alert(id: &'static str, text: String, cx: &App) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Alert)
        .aria_label(text.clone())
        .text_size(z(12.5))
        .text_color(cx.theme().danger)
        .child(text)
}

// ---- Password ------------------------------------------------------------------------------

pub enum PasswordEvent {
    /// Changed: the server signed every other computer out.
    Done,
    Cancel,
}

/// Change password (`PasswordRow`): the current one and the new one twice.
pub struct PasswordForm {
    cloud: Arc<Cloud>,
    current: Entity<InputState>,
    next: Entity<InputState>,
    confirm: Entity<InputState>,
    error: Option<String>,
    busy: bool,
}

impl EventEmitter<PasswordEvent> for PasswordForm {}

impl PasswordForm {
    pub fn new(cloud: Arc<Cloud>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut masked =
            |cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).masked(true));
        let (current, next, confirm) = (masked(cx), masked(cx), masked(cx));
        PasswordForm {
            cloud,
            current,
            next,
            confirm,
            error: None,
            busy: false,
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let read = |i: &Entity<InputState>, cx: &Context<Self>| i.read(cx).value().to_string();
        let (current, next, confirm) = (
            read(&self.current, cx),
            read(&self.next, cx),
            read(&self.confirm, cx),
        );
        self.error = if current.is_empty() {
            Some("Enter your current password.".into())
        } else {
            new_password_problem(&next, &confirm)
        };
        if self.error.is_some() {
            return cx.notify();
        }
        let Some(token) = self.cloud.token() else {
            self.error = Some("Not signed in.".into());
            return cx.notify();
        };
        self.busy = true;
        let cloud = self.cloud.clone();
        let task = cx
            .background_spawn(async move { cloud.client.change_password(&token, &current, &next) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match r {
                    Ok(()) => cx.emit(PasswordEvent::Done),
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for PasswordForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |label: &'static str, input: &Entity<InputState>, cx: &App| {
            div()
                .flex()
                .flex_col()
                .gap(z(4.))
                .child(field_label(label, cx))
                .child(Input::new(input).disabled(self.busy).aria_label(label))
        };
        div()
            .id("password-form")
            .role(Role::Form)
            .aria_label("Change password")
            .w_full()
            .max_w(z(360.))
            .flex()
            .flex_col()
            .gap(z(10.))
            .child(field("Current password", &self.current, cx))
            .child(field("New password (12+ characters)", &self.next, cx))
            .child(field("Confirm new password", &self.confirm, cx))
            .when_some(self.error.clone(), |d, e| {
                d.child(alert("password-error", e, cx))
            })
            .child(
                div()
                    .flex()
                    .gap(z(8.))
                    .child(
                        btn(
                            "password-save",
                            if self.busy {
                                "Saving…"
                            } else {
                                "Change password"
                            },
                            Btn::Primary,
                            !self.busy,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    )
                    .child(
                        btn("password-cancel", "Cancel", Btn::Ghost, !self.busy, cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(PasswordEvent::Cancel))),
                    ),
            )
    }
}

// ---- Edit profile --------------------------------------------------------------------------

pub enum ProfileEvent {
    Close,
}

/// A picture picked and not saved yet.
#[derive(Clone)]
enum NewPhoto {
    Keep,
    Remove,
    Set {
        kind: &'static str,
        bytes: Arc<Vec<u8>>,
        image: Arc<Image>,
    },
}

/// Edit profile (`ProfileDialog`): the name and picture; the password for email accounts.
pub struct ProfileDialog {
    cloud: Arc<Cloud>,
    user: CloudUser,
    name: Entity<InputState>,
    photo: NewPhoto,
    /// The server takes pictures (`config().uploads.photos`).
    uploads: bool,
    password: Option<Entity<PasswordForm>>,
    password_done: bool,
    error_name: Option<String>,
    error_photo: Option<String>,
    error_save: Option<String>,
    busy: bool,
    focus: ModalFocus,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ProfileEvent> for ProfileDialog {}

impl ProfileDialog {
    pub fn new(
        cloud: Arc<Cloud>,
        user: CloudUser,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(user.name.clone()));
        let subs = vec![cx.observe(&name, |this, _, cx| {
            this.error_name = None;
            cx.notify()
        })];
        let c = cloud.clone();
        let config = cx.background_spawn(async move { c.client.config().ok() });
        cx.spawn(async move |this, cx| {
            let config = config.await;
            let _ = this.update(cx, |this, cx| {
                this.uploads = config.is_some_and(|c| c["uploads"]["photos"] == json!(true));
                cx.notify();
            });
        })
        .detach();
        ProfileDialog {
            cloud,
            user,
            name,
            photo: NewPhoto::Keep,
            uploads: false,
            password: None,
            password_done: false,
            error_name: None,
            error_photo: None,
            error_save: None,
            busy: false,
            focus: ModalFocus::new(),
            _subs: subs,
        }
    }

    fn typed_name(&self, cx: &App) -> String {
        self.name.read(cx).value().trim().to_string()
    }

    fn changed(&self, cx: &App) -> bool {
        self.typed_name(cx) != self.user.name || !matches!(self.photo, NewPhoto::Keep)
    }

    fn pick_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a photo".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(path): Option<PathBuf> = paths.into_iter().next() else {
                return;
            };
            let read = cx
                .background_spawn(async move {
                    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    if size > PHOTO_FILE_MAX {
                        return Err(photo_problem(Some("image/png"), size).unwrap_or_default());
                    }
                    let bytes =
                        std::fs::read(&path).map_err(|e| format!("Could not read it: {e}"))?;
                    let kind = wraithgrid_cloud::image_kind(&bytes);
                    match photo_problem(kind, bytes.len() as u64) {
                        Some(p) => Err(p),
                        None => Ok((kind.unwrap_or("image/png"), bytes)),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok((kind, bytes)) => {
                        this.error_photo = None;
                        let image = Arc::new(Image::from_bytes(image_format(kind), bytes.clone()));
                        this.photo = NewPhoto::Set {
                            kind,
                            bytes: Arc::new(bytes),
                            image,
                        };
                    }
                    Err(e) => this.error_photo = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let name = self.typed_name(cx);
        self.error_name = name_problem(&name);
        if self.error_name.is_some() || !self.changed(cx) || self.busy {
            return cx.notify();
        }
        let Some(token) = self.cloud.token() else {
            self.error_save = Some("Not signed in.".into());
            return cx.notify();
        };
        self.busy = true;
        self.error_save = None;
        let cloud = self.cloud.clone();
        let rename = (name != self.user.name).then_some(name);
        let photo = self.photo.clone();
        let task = cx.background_spawn(async move {
            let c = &cloud.client;
            if let Some(n) = rename {
                let user = c.update_name(&token, &n).map_err(|e| e.message)?;
                cloud.keep_user(&token, user);
            }
            let user = match photo {
                NewPhoto::Keep => None,
                NewPhoto::Remove => Some(c.remove_photo(&token)),
                NewPhoto::Set { kind, bytes, .. } => Some(c.set_photo(&token, kind, &bytes)),
            };
            if let Some(user) = user {
                cloud.keep_user(&token, user.map_err(|e| e.message)?);
            }
            Ok::<(), String>(())
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match r {
                    Ok(()) => cx.emit(ProfileEvent::Close),
                    Err(e) => this.error_save = Some(e),
                }
                cx.notify();
            });
            cx.update(|cx| cx.refresh_windows());
        })
        .detach();
        cx.notify();
    }

    fn open_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = cx.new(|cx| PasswordForm::new(self.cloud.clone(), window, cx));
        self._subs
            .push(cx.subscribe(&form, |this, _, e: &PasswordEvent, cx| {
                this.password_done = matches!(e, PasswordEvent::Done);
                this.password = None;
                cx.notify();
            }));
        self.password = Some(form);
        cx.notify();
    }
}

impl Render for ProfileDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let current = photo(self.user.image.as_deref(), cx);
        let (shown, has) = match &self.photo {
            NewPhoto::Keep => (current, self.user.image.is_some()),
            NewPhoto::Remove => (None, false),
            NewPhoto::Set { image, .. } => (Some(image.clone()), true),
        };
        let typed = self.name.read(cx).value().to_string();
        let changed = self.changed(cx);
        let busy = self.busy;
        let uploads = self.uploads;
        frame("profile-dialog", "Edit profile", 440., window, cx)
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => cx.emit(ProfileEvent::Close),
                    "enter" if this.password.is_none() => this.save(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(header(
                "Edit profile",
                cx.listener(|_, _, _, cx| cx.emit(ProfileEvent::Close)),
                cx,
            ))
            .when(uploads || has, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(z(16.))
                        .child(user_avatar(&typed, shown, 76., cx))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(z(6.))
                                .child(
                                    div()
                                        .flex()
                                        .gap(z(8.))
                                        .when(uploads, |d| {
                                            d.child(
                                                btn(
                                                    "photo-pick",
                                                    if has {
                                                        "Change photo"
                                                    } else {
                                                        "Upload photo"
                                                    },
                                                    Btn::Plain,
                                                    !busy,
                                                    cx,
                                                )
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.pick_photo(window, cx)
                                                })),
                                            )
                                        })
                                        .when(has, |d| {
                                            d.child(
                                                btn(
                                                    "photo-remove",
                                                    "Remove",
                                                    Btn::Ghost,
                                                    !busy,
                                                    cx,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.photo = if this.user.image.is_none() {
                                                        NewPhoto::Keep
                                                    } else {
                                                        NewPhoto::Remove
                                                    };
                                                    cx.notify();
                                                })),
                                            )
                                        }),
                                )
                                .when(uploads, |d| {
                                    d.child(
                                        div()
                                            .text_size(z(12.))
                                            .text_color(theme.muted_foreground)
                                            .child("PNG, JPEG or WebP, up to 5 MB."),
                                    )
                                }),
                        ),
                )
            })
            .when_some(self.error_photo.clone(), |d, e| {
                d.child(alert("photo-error", e, cx))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(4.))
                    .child(field_label("Name", cx))
                    .child(Input::new(&self.name).disabled(busy).aria_label("Name"))
                    .when_some(self.error_name.clone(), |d, e| {
                        d.child(alert("name-error", e, cx))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(4.))
                    .child(field_label("Email", cx))
                    .child(
                        div()
                            .h(z(32.))
                            .px(z(10.))
                            .flex()
                            .items_center()
                            .rounded(z(6.))
                            .bg(theme.foreground.opacity(0.04))
                            .text_color(theme.muted_foreground)
                            .child(self.user.email.clone()),
                    ),
            )
            .when(self.user.has_password(), |d| {
                d.child(
                    div()
                        .pt(z(12.))
                        .border_t_1()
                        .border_color(theme.foreground.opacity(0.08))
                        .flex()
                        .flex_col()
                        .gap(z(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(div().flex_1().child("Password"))
                                .when(self.password.is_none(), |d| {
                                    d.child(
                                        btn(
                                            "password-open",
                                            "Change password",
                                            Btn::Plain,
                                            !busy,
                                            cx,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.open_password(window, cx)
                                            }),
                                        ),
                                    )
                                }),
                        )
                        .when(self.password_done, |d| {
                            d.child(
                                div()
                                    .text_size(z(12.5))
                                    .text_color(theme.muted_foreground)
                                    .child("Changed. Your other computers were signed out."),
                            )
                        })
                        .children(self.password.clone()),
                )
            })
            .when_some(self.error_save.clone(), |d, e| {
                d.child(alert("save-error", e, cx))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(z(8.))
                    .child(
                        btn("profile-cancel", "Cancel", Btn::Ghost, !busy, cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProfileEvent::Close))),
                    )
                    .child(
                        btn(
                            "profile-save",
                            if busy { "Saving…" } else { "Save" },
                            Btn::Primary,
                            changed && !busy,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            )
    }
}

// ---- Send feedback -------------------------------------------------------------------------

pub enum FeedbackEvent {
    Close,
}

const FEEDBACK_TYPES: [(&str, &str); 4] = [
    ("bug", "Bug"),
    ("ui", "Design"),
    ("idea", "Idea"),
    ("other", "Other"),
];

/// What `POST /v1/feedback` gets (`cloud.feedback`).
pub fn feedback_body(kind: &str, title: &str, details: &str, system: bool) -> Value {
    let mut v = json!({
        "source": "desktop",
        "type": kind,
        "title": title.trim(),
        "details": details.trim(),
    });
    if system {
        v["version"] = json!(crate::runtime::APP_VERSION);
        v["os"] = json!(format!(
            "{} {}",
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
    }
    v
}

/// Send feedback (`FeedbackDialog`): a bug, design note or idea; works signed out too.
pub struct FeedbackDialog {
    cloud: Arc<Cloud>,
    kind: usize,
    title: Entity<InputState>,
    details: Entity<TextareaState>,
    system: bool,
    error_title: Option<String>,
    error_details: Option<String>,
    error_send: Option<String>,
    busy: bool,
    sent: bool,
    focus: ModalFocus,
}

impl EventEmitter<FeedbackEvent> for FeedbackDialog {}

impl FeedbackDialog {
    pub fn new(cloud: Arc<Cloud>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        FeedbackDialog {
            cloud,
            kind: 0,
            title: cx.new(|cx| InputState::new(window, cx)),
            details: cx.new(|cx| TextareaState::new(window, cx).auto_grow(5, 12)),
            system: true,
            error_title: None,
            error_details: None,
            error_send: None,
            busy: false,
            sent: false,
            focus: ModalFocus::new(),
        }
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let title = self.title.read(cx).value().trim().to_string();
        let details = self.details.read(cx).value().trim().to_string();
        self.error_title = title.is_empty().then(|| "Enter a short summary.".into());
        self.error_details = details
            .is_empty()
            .then(|| "Say what happened or what you would like.".into());
        if self.error_title.is_some() || self.error_details.is_some() {
            return cx.notify();
        }
        self.busy = true;
        self.error_send = None;
        let body = feedback_body(FEEDBACK_TYPES[self.kind].0, &title, &details, self.system);
        let cloud = self.cloud.clone();
        let task = cx.background_spawn(async move {
            let token = cloud.token();
            cloud.client.send_feedback(token.as_deref(), &body, &[])
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match r {
                    Ok(()) => this.sent = true,
                    Err(e) => {
                        this.error_send = Some(format!(
                            "{}. Nothing was sent, and your text is still here.",
                            e.message.trim_end_matches('.')
                        ))
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for FeedbackDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let frame = frame("feedback-dialog", "Send feedback", 520., window, cx)
            .track_focus(&focus)
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(FeedbackEvent::Close);
                }
            }))
            .child(header(
                "Send feedback",
                cx.listener(|_, _, _, cx| cx.emit(FeedbackEvent::Close)),
                cx,
            ));
        if self.sent {
            return frame.child(div().child("Thanks: it reached us.")).child(
                div().flex().justify_end().child(
                    btn("feedback-done", "Close", Btn::Primary, true, cx)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(FeedbackEvent::Close))),
                ),
            );
        }
        let busy = self.busy;
        let (fill, fill2) = (
            theme.foreground.opacity(0.06),
            theme.foreground.opacity(0.12),
        );
        let seg = FEEDBACK_TYPES.iter().enumerate().map(|(i, (_, label))| {
            let on = self.kind == i;
            div()
                .id(SharedString::from(format!("fb-type-{i}")))
                .role(Role::RadioButton)
                .aria_label(*label)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .flex_1()
                .h(z(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(z(5.))
                .cursor_pointer()
                .text_size(z(13.))
                .when(on, |d| d.bg(fill2).font_weight(FontWeight::MEDIUM))
                .child(*label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.kind = i;
                    cx.notify();
                }))
        });
        let system = format!(
            "Wraithgrid {}\n{} {}",
            crate::runtime::APP_VERSION,
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        frame
            .child(
                div()
                    .id("fb-type")
                    .role(Role::RadioGroup)
                    .aria_label("Type")
                    .p(z(2.))
                    .flex()
                    .gap(z(2.))
                    .rounded(z(7.))
                    .bg(fill)
                    .children(seg),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(4.))
                    .child(field_label("Summary", cx))
                    .child(Input::new(&self.title).disabled(busy).aria_label("Summary"))
                    .when_some(self.error_title.clone(), |d, e| {
                        d.child(alert("fb-title-error", e, cx))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(4.))
                    .child(field_label("Details", cx))
                    .child(Textarea::new(&self.details).disabled(busy))
                    .when_some(self.error_details.clone(), |d, e| {
                        d.child(alert("fb-details-error", e, cx))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(z(12.))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(z(4.))
                            .child("Include system details")
                            .child(
                                div()
                                    .font_family(crate::terminal::mono(cx))
                                    .text_size(z(12.))
                                    .text_color(theme.muted_foreground)
                                    .child(if self.system {
                                        system
                                    } else {
                                        "Not included".into()
                                    }),
                            ),
                    )
                    .child(
                        Switch::new("fb-system")
                            .color(crate::theme::accent(cx))
                            .checked(self.system)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.system = *v;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(self.error_send.clone(), |d, e| {
                d.child(alert("fb-send-error", e, cx))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(z(8.))
                    .child(
                        btn("fb-cancel", "Cancel", Btn::Ghost, !busy, cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(FeedbackEvent::Close))),
                    )
                    .child(
                        btn(
                            "fb-send",
                            if busy { "Sending…" } else { "Send feedback" },
                            Btn::Primary,
                            !busy,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute (through `gpui_kit::*`); these are plain tests.
    use core::prelude::v1::test;

    #[test]
    fn reads_the_user_and_words_its_plan() {
        let u = CloudUser::from_json(&json!({
            "name": "Mara", "email": "m@x.io", "image": null, "plan": "pro",
            "status": "past_due", "providers": ["google", "email"]
        }))
        .unwrap();
        assert_eq!(u.plan_line(), "Pro plan · payment due");
        assert_eq!(u.providers_label(), "Google, Email");
        assert!(u.has_password());
        let v = CloudUser::from_json(&json!({ "name": " ", "email": "e@x.io", "plan": "free" }))
            .unwrap();
        assert_eq!(v.name, "e@x.io");
        assert_eq!(v.plan_line(), "Free plan");
        assert_eq!(v.providers_label(), "Email");
        assert!(!v.has_password());
        assert_eq!(CloudUser::from_json(&json!({})), None);
    }

    #[test]
    fn checks_names_passwords_and_photos() {
        assert_eq!(name_problem("  ").as_deref(), Some("Enter your name."));
        assert!(name_problem(&"a".repeat(101)).is_some());
        assert_eq!(name_problem(" Mara "), None);
        assert_eq!(
            new_password_problem("short", "short").as_deref(),
            Some("Use at least 12 characters.")
        );
        assert_eq!(
            new_password_problem("long enough pw", "long enough px").as_deref(),
            Some("The passwords don't match.")
        );
        assert_eq!(
            new_password_problem("long enough pw", "long enough pw"),
            None
        );
        assert!(new_password_problem(&"x".repeat(129), &"x".repeat(129)).is_some());
        assert!(photo_problem(None, 10).is_some());
        assert_eq!(
            photo_problem(Some("image/png"), 6 * 1024 * 1024).as_deref(),
            Some("That image is 6.0 MB. Choose one up to 5 MB.")
        );
        assert_eq!(photo_problem(Some("image/webp"), 1000), None);
    }

    #[test]
    fn feedback_carries_system_details_only_when_asked() {
        let v = feedback_body("bug", " It broke ", " details ", false);
        assert_eq!(v["title"], "It broke");
        assert_eq!(v["source"], "desktop");
        assert!(v.get("version").is_none());
        let v = feedback_body("idea", "a", "b", true);
        assert_eq!(v["version"], crate::runtime::APP_VERSION);
    }
}

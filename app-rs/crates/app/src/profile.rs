//! The Wraithgrid account's own screens (`ProfileDialog.tsx`, `CloudAccountRow.tsx`,
//! `FeedbackDialog.tsx`, `UserAvatar.tsx`): who is signed in, Edit profile (name and photo),
//! the password, and Send feedback. Every server call runs on a background thread.

use crate::tokens::cpx;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use wraithgrid_i18n::{mark, t, tr};

use crate::switch::Switch;
use gpui_kit::component::input::{self, Input, InputState, Textarea, TextareaState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};

use crate::a11y::A11y as _;
use crate::cloud::Cloud;
use crate::dialogs::ModalFocus;
use wraithgrid_core::photo::{self as crop, Crop, Picture};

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
            "team" => t!("Team").into(),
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
        let plan = t!("{name} plan", name = self.plan_label());
        if self.status == "past_due" {
            format!("{plan} {}", t!("· payment due"))
        } else {
            plan
        }
    }

    /// How the account signs in: "Google, Email".
    pub fn providers_label(&self) -> String {
        let names: Vec<&str> = self
            .providers
            .iter()
            .map(|p| match p.as_str() {
                "google" => "Google",
                "github" => "GitHub",
                _ => t!("Email"),
            })
            .collect();
        if names.is_empty() {
            t!("Email").into()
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
        return Some(t!("Enter your name.").into());
    }
    (n.encode_utf16().count() > 100).then(|| t!("Use at most 100 characters.").into())
}

/// For a new password: long enough, and the same twice.
pub fn new_password_problem(password: &str, confirm: &str) -> Option<String> {
    let n = password.encode_utf16().count();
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
    (confirm != password).then(|| t!("The passwords don't match.").into())
}

/// A picked picture: a PNG, JPEG or WebP image up to 5 MB.
pub fn photo_problem(kind: Option<&str>, size: u64) -> Option<String> {
    if kind.is_none() {
        return Some(t!("That file is not a PNG, JPEG or WebP image.").into());
    }
    (size > PHOTO_FILE_MAX).then(|| {
        t!(
            "That image is {size} MB. Choose one up to 5 MB.",
            size = wraithgrid_i18n::decimal(size as f64 / 1_048_576.0, 1)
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
        // `.user-photo`: `object-fit: cover`, so a non-square picture fills the circle.
        Some(i) => img(i)
            .size(size)
            .flex_none()
            .rounded_full()
            .object_fit(ObjectFit::Cover)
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
    let room = (window.viewport_size().height - cpx(114.)).max(cpx(160.));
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
        .rounded(crate::tokens::r3())
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .shadow_lg()
        .text_size(z(13.))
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
                .a11y_button(t!("Close (Esc)"))
                .size(z(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .child(crate::motion::glow(
                    None,
                    theme.foreground.opacity(0.06),
                    z(6.),
                ))
                .children(crate::icons::named("Close", z(16.), theme.muted_foreground))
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
    let kind = match kind {
        Btn::Plain => crate::page::Btn::Plain,
        Btn::Primary => crate::page::Btn::Primary,
        Btn::Ghost => crate::page::Btn::Ghost,
    };
    crate::page::btn(
        ElementId::Name(id.into()),
        label,
        None,
        kind,
        false,
        enabled,
        cx,
    )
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
        .text_size(z(13.))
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
            Some(t!("Enter your current password.").into())
        } else {
            new_password_problem(&next, &confirm)
        };
        if self.error.is_some() {
            return cx.notify();
        }
        let Some(token) = self.cloud.token() else {
            self.error = Some(t!("Not signed in.").into());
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
                .child(crate::page::soft(
                    Input::new(input).disabled(self.busy).aria_label(label),
                    cx,
                ))
        };
        div()
            .id("password-form")
            .role(Role::Form)
            .aria_label(t!("Change password"))
            .w_full()
            .max_w(z(360.))
            .flex()
            .flex_col()
            .gap(z(10.))
            .child(field(t!("Current password"), &self.current, cx))
            .child(field(t!("New password (12+ characters)"), &self.next, cx))
            .child(field(t!("Confirm new password"), &self.confirm, cx))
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
                                t!("Saving…")
                            } else {
                                t!("Change password")
                            },
                            Btn::Primary,
                            !self.busy,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    )
                    .child(
                        btn("password-cancel", t!("Cancel"), Btn::Ghost, !self.busy, cx)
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

/// A drag in the crop frame (`setPointerCapture`): its moves reach the frame wherever the
/// pointer goes.
#[derive(Clone)]
struct PhotoPan;

impl Render for PhotoPan {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The crop step (`Position` in ProfileDialog.tsx): a picked picture placed in the round frame
/// by dragging, the arrow keys, the wheel and the Zoom slider.
struct Position {
    picture: Arc<Picture>,
    /// The working copy as an image the window can draw.
    preview: Arc<Image>,
    crop: Crop,
    zoom: Entity<SliderState>,
    frame: FocusHandle,
    focused: bool,
    /// Where the pointer was at the drag's last move.
    last: Option<Point<Pixels>>,
    /// The JPEG is being made.
    using: bool,
    _zoom: Subscription,
}

/// A picked or dropped file as a picture to place, and its working copy as a JPEG to draw;
/// else what the dialog says (`take` in ProfileDialog.tsx).
fn read_photo(path: &Path) -> Result<(Picture, Vec<u8>), String> {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if size > PHOTO_FILE_MAX {
        return Err(photo_problem(Some("image/png"), size).unwrap_or_default());
    }
    let bytes = std::fs::read(path).map_err(|e| t!("Could not read it: {e}", e = e))?;
    if let Some(p) = photo_problem(wraithgrid_cloud::image_kind(&bytes), bytes.len() as u64) {
        return Err(p);
    }
    let picture = Picture::decode(&bytes)?;
    let preview = picture
        .preview_jpeg()
        .map_err(|_| tr(crop::UNREADABLE).to_string())?;
    Ok((picture, preview))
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
    /// The crop step, drawn in the form's place while a picture is placed.
    position: Option<Position>,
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
            position: None,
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
            prompt: Some(t!("Choose a photo").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(path): Option<PathBuf> = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| this.take_photo(path, cx));
        })
        .detach();
    }

    /// A picked or dropped file: checked and decoded off the window's thread, then the crop
    /// step, or the reason it can't be a picture.
    pub fn take_photo(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let read = cx.background_spawn(async move { read_photo(&path) });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok((picture, preview)) => {
                        this.error_photo = None;
                        this.position = Some(this.new_position(picture, preview, cx));
                    }
                    Err(e) => this.error_photo = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Debug builds (`WRAITHGRID_PROFILE_PHOTO`): as if the server took pictures, then `path`
    /// as a drop gives it, for screenshots without the server or a file dialog.
    pub fn take_photo_for_test(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if cfg!(debug_assertions) {
            self.uploads = true;
            self.take_photo(path, cx);
        }
    }

    fn new_position(
        &mut self,
        picture: Picture,
        preview: Vec<u8>,
        cx: &mut Context<Self>,
    ) -> Position {
        let zoom = cx.new(|_| {
            SliderState::new()
                .min(1.)
                .max(crop::ZOOM_MAX)
                .step(0.01)
                .default_value(1.)
        });
        let sub = cx.subscribe(&zoom, |this, _, e: &SliderEvent, cx| {
            if let (SliderEvent::Change(v), Some(p)) = (e, this.position.as_mut()) {
                p.crop = p
                    .crop
                    .zoomed(v.start(), p.picture.width(), p.picture.height());
                cx.notify();
            }
        });
        Position {
            picture: Arc::new(picture),
            preview: Arc::new(Image::from_bytes(ImageFormat::Jpeg, preview)),
            crop: Crop::default(),
            zoom,
            frame: cx.focus_handle().tab_stop(true),
            focused: false,
            last: None,
            using: false,
            _zoom: sub,
        }
    }

    /// The crop moved by the keys, a drag or the wheel; the slider follows the zoom.
    fn set_crop(
        &mut self,
        f: impl FnOnce(Crop, u32, u32) -> Crop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.position.as_mut() else {
            return;
        };
        let next = f(p.crop, p.picture.width(), p.picture.height());
        if next.zoom != p.crop.zoom {
            p.zoom
                .update(cx, |s, cx| s.set_value(next.zoom, window, cx));
        }
        p.crop = next;
        cx.notify();
    }

    /// Use photo: the frame's square as a 256 × 256 JPEG, made off the window's thread.
    fn use_position(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.position.as_mut().filter(|p| !p.using) else {
            return;
        };
        p.using = true;
        let (picture, c) = (p.picture.clone(), p.crop);
        let jpeg = cx.background_spawn(async move { picture.crop_jpeg(c) });
        cx.spawn(async move |this, cx| {
            let jpeg = jpeg.await;
            let _ = this.update(cx, |this, cx| {
                this.position = None;
                match jpeg {
                    Ok(bytes) => {
                        this.error_photo = None;
                        let image = Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes.clone()));
                        this.photo = NewPhoto::Set {
                            kind: "image/jpeg",
                            bytes: Arc::new(bytes),
                            image,
                        };
                    }
                    Err(_) => this.error_photo = Some(tr(crop::UNREADABLE).into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let name = self.typed_name(cx);
        self.error_name = name_problem(&name);
        if self.error_name.is_some() || !self.changed(cx) || self.busy {
            return cx.notify();
        }
        let Some(token) = self.cloud.token() else {
            self.error_save = Some(t!("Not signed in.").into());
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
        if self.position.is_some() {
            return self.render_position(focus, window, cx);
        }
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
        frame("profile-dialog", t!("Edit profile"), 440., window, cx)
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
                t!("Edit profile"),
                cx.listener(|_, _, _, cx| cx.emit(ProfileEvent::Close)),
                cx,
            ))
            .when(uploads || has, |d| {
                // `.prof-photo`: an image dropped on the row is taken as a picked one; while one
                // is dragged over it, a 1.5px `--fa` ring inside (`.prof-photo.drag`).
                let ring = crate::theme::faint(cx);
                d.child(
                    div()
                        .id("photo-row")
                        .flex()
                        .items_center()
                        .gap(z(16.))
                        .m(z(-6.))
                        .p(z(6.))
                        .rounded(crate::tokens::r3())
                        .when(uploads && !busy, |d| {
                            d.drag_over::<ExternalPaths>(move |s, _, _, _| {
                                s.shadow(vec![BoxShadow {
                                    color: ring,
                                    offset: point(px(0.), px(0.)),
                                    blur_radius: px(0.),
                                    spread_radius: px(1.5),
                                    inset: true,
                                }])
                            })
                            .on_drop(cx.listener(
                                |this, paths: &ExternalPaths, _, cx| {
                                    if let Some(path) = paths.paths().first() {
                                        this.take_photo(path.clone(), cx);
                                    }
                                },
                            ))
                        })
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
                                                        t!("Change photo")
                                                    } else {
                                                        t!("Upload photo")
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
                                                    t!("Remove"),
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
                                            .child(t!(
                                                "Or drop an image here. PNG, JPEG or WebP, up \
                                                 to 5 MB."
                                            )),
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
                    .child(field_label(t!("Name"), cx))
                    .child(crate::page::soft(
                        Input::new(&self.name).disabled(busy).aria_label(t!("Name")),
                        cx,
                    ))
                    .when_some(self.error_name.clone(), |d, e| {
                        d.child(alert("name-error", e, cx))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(4.))
                    .child(field_label(t!("Email"), cx))
                    .child(
                        div()
                            .h(z(32.))
                            .px(z(10.))
                            .flex()
                            .items_center()
                            .rounded(crate::tokens::r2())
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
                                .child(div().flex_1().child(t!("Password")))
                                .when(self.password.is_none(), |d| {
                                    d.child(
                                        btn(
                                            "password-open",
                                            t!("Change password"),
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
                                    .text_size(z(13.))
                                    .text_color(theme.muted_foreground)
                                    .child(t!("Changed. Your other computers were signed out.")),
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
                        btn("profile-cancel", t!("Cancel"), Btn::Ghost, !busy, cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProfileEvent::Close))),
                    )
                    .child(
                        btn(
                            "profile-save",
                            if busy { t!("Saving…") } else { t!("Save") },
                            Btn::Primary,
                            changed && !busy,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            )
            .into_any_element()
    }
}

impl ProfileDialog {
    /// "Position photo" (`.prof-crop`): the picture in a 240px frame (radius `--sheet-r`) under
    /// a round window (`.prof-frame::after`: 55% black outside, a 1.5px white ring), the Zoom
    /// slider, then Back and Use photo. Esc goes Back, Enter uses the photo.
    fn render_position(
        &mut self,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        /// The dark band past the circle: wide enough to reach the frame's corners.
        const SHADE: f32 = 60.;
        /// The band that rounds the frame's corners off in the dialog's colour.
        const CORNER: f32 = 20.;
        let theme = cx.theme().clone();
        let Some(p) = self.position.as_mut() else {
            return div().into_any_element();
        };
        if !p.focused {
            p.focused = true;
            window.focus(&p.frame, cx);
        }
        let at = crop::placement(p.crop, p.picture.width(), p.picture.height(), crop::FRAME);
        let (preview, zoom, using) = (p.preview.clone(), p.zoom.clone(), p.using);
        // Window px per CSS px (the app's sizes are rems of 16 CSS px).
        let css = f32::from(window.rem_size()) / 16.;
        let picture = div()
            .id("photo-frame")
            .role(Role::Image)
            .aria_label(t!("Photo position. Drag, or use the arrow keys."))
            .track_focus(&p.frame)
            .relative()
            .flex_none()
            .size(z(crop::FRAME))
            .overflow_hidden()
            .cursor(CursorStyle::OpenHand)
            .active(|s| s.cursor(CursorStyle::ClosedHand))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    if let Some(p) = this.position.as_mut() {
                        p.last = Some(e.position);
                        window.focus(&p.frame, cx);
                    }
                }),
            )
            .on_drag(PhotoPan, |pan, _, _, cx| cx.new(|_| pan.clone()))
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<PhotoPan>, window, cx| {
                    let at = e.event.position;
                    let Some(last) = this.position.as_mut().and_then(|p| p.last.replace(at)) else {
                        return;
                    };
                    let per = css * crop::FRAME;
                    let (dx, dy) = (
                        f32::from(at.x - last.x) / per,
                        f32::from(at.y - last.y) / per,
                    );
                    this.set_crop(|c, w, h| c.moved(dx, dy, w, h), window, cx);
                }),
            )
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, window, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(crop::WHEEL_LINE * css)).y) / css;
                this.set_crop(|c, w, h| c.wheeled(dy, w, h), window, cx);
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let key = e.keystroke.key.clone();
                if Crop::default().nudged(&key, 1, 1).is_none() {
                    return;
                }
                this.set_crop(|c, w, h| c.nudged(&key, w, h).unwrap_or(c), window, cx);
                cx.stop_propagation();
            }))
            .child(
                img(preview)
                    .absolute()
                    .left(z(at.left))
                    .top(z(at.top))
                    .w(z(at.width))
                    .h(z(at.height))
                    .object_fit(ObjectFit::Fill),
            )
            .child(
                div()
                    .absolute()
                    .left(z(-SHADE))
                    .top(z(-SHADE))
                    .size(z(crop::FRAME + 2. * SHADE))
                    .rounded_full()
                    .border(z(SHADE))
                    .border_color(black().opacity(0.55)),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .border(z(1.5))
                    .border_color(white().opacity(0.85)),
            )
            .child(
                div()
                    .absolute()
                    .left(z(-CORNER))
                    .top(z(-CORNER))
                    .size(z(crop::FRAME + 2. * CORNER))
                    .rounded(z(9. + CORNER))
                    .border(z(CORNER))
                    .border_color(theme.popover),
            );
        frame("profile-dialog", t!("Position photo"), 440., window, cx)
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => this.position = None,
                    "enter" => this.use_position(cx),
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .h(z(26.))
                    .flex()
                    .items_center()
                    .text_size(z(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("Position photo")),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(z(18.))
                    .child(picture)
                    .child(
                        div()
                            .w(z(crop::FRAME))
                            .flex()
                            .items_center()
                            .gap(z(12.))
                            .text_color(theme.muted_foreground)
                            .child(t!("Zoom"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(Slider::new(&zoom).accessibility_label(t!("Zoom"))),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(z(8.))
                    .child(
                        btn("photo-back", t!("Back"), Btn::Ghost, !using, cx).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.position = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        btn("photo-use", t!("Use photo"), Btn::Primary, !using, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.use_position(cx))),
                    ),
            )
            .into_any_element()
    }
}

// ---- Send feedback -------------------------------------------------------------------------

pub enum FeedbackEvent {
    Close,
}

const FEEDBACK_TYPES: [(&str, &str); 4] = [
    ("bug", mark!("Bug")),
    ("ui", mark!("Design")),
    ("idea", mark!("Idea")),
    ("other", mark!("Other")),
];

/// What `POST /v1/feedback` gets (`cloud.feedback`): `rating` (1–5) only when one was given.
pub fn feedback_body(kind: &str, title: &str, details: &str, rating: u8, system: bool) -> Value {
    let mut v = json!({
        "source": "desktop",
        "type": kind,
        "title": title.trim(),
        "details": details.trim(),
    });
    if (1..=5).contains(&rating) {
        v["rating"] = json!(rating);
    }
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

// Which files may go with feedback, and how they are named (`lib/feedback.ts`, server#46).

pub const FEEDBACK_FILES_MAX: usize = 5;
pub const FEEDBACK_FILE_BYTES: u64 = 5 * 1024 * 1024;

fn file_ext(name: &str) -> Option<String> {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())
}

/// A file's type by its name (a path carries no type); None when it can't go with feedback.
pub fn feedback_kind(name: &str) -> Option<&'static str> {
    Some(match file_ext(name)?.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "zip" => "application/zip",
        _ => return None,
    })
}

/// `isImage`: shown as a thumbnail.
pub fn is_image(kind: &str) -> bool {
    matches!(
        kind,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    )
}

/// `sizeText`: "12 KB", "1.4 MB".
pub fn size_text(n: u64) -> String {
    if n < 1_048_576 {
        format!("{} KB", ((n as f64 / 1024.).round() as u64).max(1))
    } else {
        format!("{:.1} MB", n as f64 / 1_048_576.)
    }
}

/// `fileName`: a pasted picture has no real name: `screenshot-1.png`, then -2…
pub fn feedback_file_name(name: &str, kind: &str, taken: &[&str]) -> String {
    if (!name.is_empty() && name != "image.png") || !is_image(kind) {
        return name.to_string();
    }
    let ext = kind.trim_start_matches("image/").replace("jpeg", "jpg");
    (1..)
        .map(|i| format!("screenshot-{i}.{ext}"))
        .find(|n| !taken.contains(&n.as_str()))
        .unwrap_or_default()
}

/// `fileProblem`: why a file can't go with feedback (`count` already attached), or None.
pub fn file_problem(name: &str, size: u64, count: usize) -> Option<String> {
    if feedback_kind(name).is_none() {
        let name = if name.is_empty() {
            t!("That item")
        } else {
            name
        };
        return Some(t!("{name} is not a supported type.", name = name));
    }
    if size == 0 {
        return Some(t!("{name} is empty.", name = name));
    }
    if size > FEEDBACK_FILE_BYTES {
        return Some(t!(
            "{name} is {size}. The limit is 5 MB.",
            name = name,
            size = size_text(size)
        ));
    }
    if count >= FEEDBACK_FILES_MAX {
        return Some(t!(
            "You can attach up to {FEEDBACK_FILES_MAX} files.",
            FEEDBACK_FILES_MAX = FEEDBACK_FILES_MAX
        ));
    }
    None
}

/// "Report this" on a chat that stopped: the form opens as a Bug with this title, and the
/// log attached as `agent.log`.
pub struct FeedbackReport {
    pub title: String,
    pub log: String,
}

/// A file going with the feedback.
struct FbFile {
    name: String,
    kind: String,
    bytes: Arc<Vec<u8>>,
    image: Option<Arc<Image>>,
}

impl FbFile {
    fn new(name: String, kind: &str, bytes: Vec<u8>) -> FbFile {
        let image = is_image(kind).then(|| {
            Arc::new(Image::from_bytes(
                feedback_image_format(kind),
                bytes.clone(),
            ))
        });
        FbFile {
            name,
            kind: kind.to_string(),
            bytes: Arc::new(bytes),
            image,
        }
    }
}

fn feedback_image_format(kind: &str) -> ImageFormat {
    match kind {
        "image/gif" => ImageFormat::Gif,
        _ => image_format(kind),
    }
}

/// A file offered to the form: a path (picked or dropped), or bytes (pasted).
enum Incoming {
    Path(PathBuf),
    Bytes {
        name: String,
        kind: &'static str,
        bytes: Vec<u8>,
    },
}

/// Send feedback (`FeedbackDialog`): a bug, design note or idea, with files attached, pasted
/// or dropped, and an optional rating; works signed out too.
pub struct FeedbackDialog {
    cloud: Arc<Cloud>,
    kind: usize,
    title: Entity<InputState>,
    details: Entity<TextareaState>,
    rating: u8,
    system: bool,
    files: Vec<FbFile>,
    /// The server takes files with feedback (`uploads.feedbackFiles` in its config).
    uploads: bool,
    /// The image viewer over the attached pictures: which one.
    viewer: Option<usize>,
    error_title: Option<String>,
    error_details: Option<String>,
    error_files: Option<String>,
    error_send: Option<String>,
    busy: bool,
    sent: bool,
    focus: ModalFocus,
}

impl EventEmitter<FeedbackEvent> for FeedbackDialog {}

impl FeedbackDialog {
    pub fn new(
        cloud: Arc<Cloud>,
        report: Option<FeedbackReport>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = cx.new(|cx| {
            let mut s = InputState::new(window, cx);
            if let Some(r) = &report {
                s.set_value(r.title.clone(), window, cx);
            }
            s
        });
        let files = report
            .map(|r| {
                vec![FbFile::new(
                    "agent.log".into(),
                    "text/plain",
                    r.log.into_bytes(),
                )]
            })
            .unwrap_or_default();
        // Whether the server takes files, asked once off the window's thread.
        let ask = cloud.clone();
        let task = cx.background_spawn(async move { ask.feedback_files() });
        cx.spawn(async move |this, cx| {
            let uploads = task.await;
            let _ = this.update(cx, |this, cx| {
                this.uploads = uploads;
                cx.notify();
            });
        })
        .detach();
        FeedbackDialog {
            cloud,
            kind: 0,
            title,
            details: cx.new(|cx| TextareaState::new(window, cx).auto_grow(5, 12)),
            rating: 0,
            system: true,
            files,
            uploads: false,
            viewer: None,
            error_title: None,
            error_details: None,
            error_files: None,
            error_send: None,
            busy: false,
            sent: false,
            focus: ModalFocus::new(),
        }
    }

    /// `add`: each file checked against the rules (refused ones said why, inline), the same
    /// file twice kept once.
    fn add(&mut self, incoming: Vec<Incoming>, cx: &mut Context<Self>) {
        if !self.uploads || self.busy || incoming.is_empty() {
            return;
        }
        let mut problems: Vec<String> = vec![];
        for item in incoming {
            let (name, size) = match &item {
                Incoming::Path(p) => (
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    std::fs::metadata(p)
                        .ok()
                        .filter(|m| m.is_file())
                        .map_or(0, |m| m.len()),
                ),
                Incoming::Bytes { name, kind, bytes } => {
                    let taken: Vec<&str> = self.files.iter().map(|f| f.name.as_str()).collect();
                    (feedback_file_name(name, kind, &taken), bytes.len() as u64)
                }
            };
            if let Some(p) = file_problem(&name, size, self.files.len()) {
                problems.push(p);
                continue;
            }
            if self
                .files
                .iter()
                .any(|f| f.name == name && f.bytes.len() as u64 == size)
            {
                continue;
            }
            let kind = feedback_kind(&name).unwrap_or("application/octet-stream");
            let bytes = match item {
                Incoming::Path(p) => match std::fs::read(&p) {
                    Ok(b) => b,
                    Err(e) => {
                        problems.push(t!("{name} could not be read ({e}).", name = name, e = e));
                        continue;
                    }
                },
                Incoming::Bytes { bytes, .. } => bytes,
            };
            self.files.push(FbFile::new(name, kind, bytes));
        }
        self.error_files = (!problems.is_empty()).then(|| problems.join(" "));
        cx.notify();
    }

    /// Files dropped on the dialog or picked with Attach files.
    pub fn add_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        self.add(paths.iter().cloned().map(Incoming::Path).collect(), cx);
    }

    /// "Attach files": the system's file chooser, several at once.
    fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t!("Attach").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| this.add_paths(&paths, cx));
        })
        .detach();
    }

    /// Ctrl+V: pictures and copied files on the clipboard are attached; true when something
    /// was (text is left to the field being typed in).
    fn paste_files(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.uploads {
            return false;
        }
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let mut incoming = vec![];
        for e in item.entries() {
            match e {
                ClipboardEntry::Image(image) => {
                    let kind = match image.format {
                        ImageFormat::Png => "image/png",
                        ImageFormat::Jpeg => "image/jpeg",
                        ImageFormat::Webp => "image/webp",
                        ImageFormat::Gif => "image/gif",
                        _ => "",
                    };
                    incoming.push(Incoming::Bytes {
                        name: String::new(),
                        kind,
                        bytes: image.bytes.clone(),
                    });
                }
                // Files copied in a file manager arrive as `file://` lines.
                ClipboardEntry::String(s) => {
                    let lines: Vec<&str> = s.text().lines().map(str::trim).collect();
                    if !lines.is_empty() && lines.iter().all(|l| l.starts_with("file://")) {
                        incoming.extend(
                            lines
                                .iter()
                                .filter_map(|l| file_uri_path(l))
                                .map(Incoming::Path),
                        );
                    }
                }
                _ => {}
            }
        }
        if incoming.is_empty() {
            return false;
        }
        self.add(incoming, cx);
        true
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let title = self.title.read(cx).value().trim().to_string();
        let details = self.details.read(cx).value().trim().to_string();
        self.error_title = title
            .is_empty()
            .then(|| t!("Enter a short summary.").into());
        self.error_details = details
            .is_empty()
            .then(|| t!("Say what happened or what you would like.").into());
        if self.error_title.is_some() || self.error_details.is_some() {
            return cx.notify();
        }
        self.busy = true;
        self.error_send = None;
        let body = feedback_body(
            FEEDBACK_TYPES[self.kind].0,
            &title,
            &details,
            self.rating,
            self.system,
        );
        let files: Vec<wraithgrid_cloud::UploadFile> = self
            .files
            .iter()
            .map(|f| wraithgrid_cloud::UploadFile {
                name: f.name.clone(),
                kind: f.kind.clone(),
                bytes: f.bytes.as_ref().clone(),
            })
            .collect();
        let cloud = self.cloud.clone();
        let task = cx.background_spawn(async move {
            let token = cloud.token();
            cloud.client.send_feedback(token.as_deref(), &body, &files)
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match r {
                    Ok(()) => this.sent = true,
                    Err(e) => {
                        this.error_send = Some(t!(
                            "{e}. Nothing was sent, and your text is still here.",
                            e = e.message.trim_end_matches('.')
                        ))
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn images(&self) -> Vec<Arc<Image>> {
        self.files.iter().filter_map(|f| f.image.clone()).collect()
    }

    /// The attach row, the file list and its refusals (`fb-attach`, `fb-files`).
    fn attachments(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let busy = self.busy;
        let fa = theme.muted_foreground.opacity(0.72);
        let mut image_at = 0;
        let rows: Vec<AnyElement> = self
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let thumb = div()
                    .id(SharedString::from(format!("fb-th-{i}")))
                    .w(z(44.))
                    .h(z(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .rounded(crate::tokens::r1())
                    .bg(theme.foreground.opacity(0.06));
                let thumb = match &f.image {
                    Some(image) => {
                        let at = image_at;
                        image_at += 1;
                        thumb
                            .a11y_button(t!("View {name}", name = f.name))
                            .cursor_pointer()
                            .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.viewer = Some(at);
                                cx.notify();
                            }))
                    }
                    None => thumb.children(crate::icons::named("File", z(14.), fa)),
                };
                div()
                    .min_h(z(40.))
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .child(thumb)
                    .child(div().flex_1().min_w_0().truncate().child(f.name.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_size(z(12.))
                            .text_color(fa)
                            .child(size_text(f.bytes.len() as u64)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("fb-rm-{i}")))
                            .a11y_button(t!("Remove {name}", name = f.name))
                            .size(z(26.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(crate::tokens::r2())
                            .when(!busy, |d| {
                                d.cursor_pointer().child(crate::motion::glow(
                                    None,
                                    theme.foreground.opacity(0.06),
                                    z(6.),
                                ))
                            })
                            .children(crate::icons::named("Close", z(12.), theme.muted_foreground))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.busy && i < this.files.len() {
                                    this.files.remove(i);
                                    this.error_files = None;
                                    this.viewer = None;
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(z(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .child(
                        // `.btn` with the paperclip before its words.
                        div()
                            .id("fb-attach")
                            .a11y_button(t!("Attach files"))
                            .h(z(30.))
                            .px(z(13.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(z(6.))
                            .rounded(crate::tokens::r2())
                            .text_size(z(13.))
                            .bg(theme.foreground.opacity(0.06))
                            .when(!busy, |d| {
                                d.cursor_pointer().child(crate::motion::glow(
                                    None,
                                    theme.foreground.opacity(0.1),
                                    z(6.),
                                ))
                            })
                            .when(busy, |d| d.opacity(0.45))
                            .children(crate::icons::named("Paperclip", z(13.), theme.foreground))
                            .child(t!("Attach files"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if !this.busy {
                                    this.pick_files(window, cx)
                                }
                            })),
                    )
                    .child(
                        div()
                            .text_size(z(12.))
                            .text_color(theme.muted_foreground)
                            .child(t!("Or paste or drop them here. Up to 5 files, 5 MB each.")),
                    ),
            )
            .when(!rows.is_empty(), |d| {
                d.child(
                    div()
                        .id("fb-files")
                        .role(Role::List)
                        .aria_label(t!("Attached files"))
                        .mt(z(2.))
                        .flex()
                        .flex_col()
                        .children(rows),
                )
            })
            .when_some(self.error_files.clone(), |d, e| {
                d.child(alert("fb-files-error", e, cx))
            })
    }

    /// "How is Wraithgrid so far?" with five stars; the same star again clears it.
    fn stars(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let fa = theme.muted_foreground.opacity(0.72);
        let star = crate::icons_svg::icon_body("Star").unwrap_or_default();
        let filled = star.replace("<path ", "<path fill=\"#000\" ");
        let busy = self.busy;
        div()
            .flex()
            .flex_col()
            .gap(z(4.))
            .child(
                div()
                    .flex()
                    .gap(z(6.))
                    .text_size(z(12.))
                    .text_color(theme.muted_foreground)
                    .child(t!("How is Wraithgrid so far?"))
                    .child(div().text_color(fa).child(t!("Optional"))),
            )
            .child(
                div()
                    .id("fb-stars")
                    .role(Role::RadioGroup)
                    .aria_label(t!("Rating"))
                    .ml(z(-6.))
                    .flex()
                    .children((1..=5u8).map(|n| {
                        let on = n <= self.rating;
                        div()
                            .id(SharedString::from(format!("fb-star-{n}")))
                            .role(Role::RadioButton)
                            .aria_label(t!("{at} of {n}", at = n, n = 5))
                            .aria_toggled(if self.rating == n {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .size(z(30.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!busy, |d| d.cursor_pointer())
                            .child(crate::icons::stroke(
                                if on { &filled } else { star },
                                z(16.),
                                if on { theme.foreground } else { fa },
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.busy {
                                    this.rating = if this.rating == n { 0 } else { n };
                                }
                                cx.notify();
                            }))
                    })),
            )
    }

    /// The pictures attached, full size over the window (`ImageViewer`): ← → step, Esc or a
    /// click closes.
    fn image_viewer(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let images = self.images();
        let at = self.viewer.filter(|i| *i < images.len())?;
        let size = window.viewport_size();
        let theme = cx.theme().clone();
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("fb-viewer")
                        .a11y_dialog(t!("Image viewer"))
                        .occlude()
                        .cursor_pointer()
                        .w(size.width)
                        .h(size.height)
                        .bg(hsla(0., 0., 0., 0.85))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.viewer = None;
                            cx.notify();
                        }))
                        .child(
                            img(images[at].clone())
                                .max_w(size.width * 0.9)
                                .max_h(size.height * 0.85)
                                .object_fit(ObjectFit::Contain),
                        )
                        .child(
                            div()
                                .text_size(rems(0.8125))
                                .text_color(theme.muted_foreground)
                                .child(t!(
                                    "Image {at} of {images} · ← → · Esc closes",
                                    at = at + 1,
                                    images = images.len()
                                )),
                        ),
                ),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if let Some(at) = self.viewer {
            let n = self.images().len().max(1);
            match key {
                "escape" => self.viewer = None,
                "left" => self.viewer = Some((at + n - 1) % n),
                "right" => self.viewer = Some((at + 1) % n),
                _ => return,
            }
            cx.stop_propagation();
            return cx.notify();
        }
        // Ctrl+V outside a field (inside one it comes as the field's Paste).
        if key == "v" && e.keystroke.modifiers.secondary(cx) && self.paste_files(cx) {
            return cx.stop_propagation();
        }
        if key == "escape" {
            cx.stop_propagation();
            cx.emit(FeedbackEvent::Close);
        }
    }
}

/// `file:///home/a/b%20c.png` → the path.
fn file_uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let path = String::from_utf8(out).ok()?;
    // Windows: `file:///C:/x` → `C:/x` (only before a drive letter).
    #[cfg(windows)]
    let path = match path.as_bytes() {
        [b'/', d, b':', ..] if d.is_ascii_alphabetic() => path[1..].to_string(),
        _ => path,
    };
    Some(PathBuf::from(path))
}

impl Render for FeedbackDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let uploads = self.uploads;
        let frame = frame("feedback-dialog", t!("Send feedback"), 520., window, cx)
            .track_focus(&focus)
            .relative()
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| this.key(e, cx)))
            .child(header(
                t!("Send feedback"),
                cx.listener(|_, _, _, cx| cx.emit(FeedbackEvent::Close)),
                cx,
            ));
        if self.sent {
            return frame
                .child(div().child(t!("Thanks: it reached us.")))
                .child(
                    div().flex().justify_end().child(
                        btn("feedback-done", t!("Close"), Btn::Primary, true, cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(FeedbackEvent::Close))),
                    ),
                );
        }
        let busy = self.busy;
        let attachments = uploads.then(|| self.attachments(cx));
        let stars = self.stars(cx);
        let viewer = self.image_viewer(window, cx);
        let (fill, fill2) = (
            theme.foreground.opacity(0.06),
            theme.foreground.opacity(0.12),
        );
        let seg = FEEDBACK_TYPES.iter().enumerate().map(|(i, (_, label))| {
            let on = self.kind == i;
            div()
                .id(SharedString::from(format!("fb-type-{i}")))
                .role(Role::RadioButton)
                .aria_label(tr(label))
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .flex_1()
                .h(z(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::tokens::r1())
                .cursor_pointer()
                .text_size(z(13.))
                .when(on, |d| d.bg(fill2).font_weight(FontWeight::MEDIUM))
                .child(tr(label))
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
            .group("fb")
            // A picture or copied file pasted into a field is attached instead of typed.
            .capture_action(cx.listener(|this, _: &input::Paste, _, cx| {
                if this.paste_files(cx) {
                    cx.stop_propagation();
                }
            }))
            .when(uploads, |d| {
                d.on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                    this.add_paths(paths.paths(), cx)
                }))
            })
            .child(
                div()
                    .id("fb-type")
                    .role(Role::RadioGroup)
                    .aria_label(t!("Type"))
                    .p(z(2.))
                    .flex()
                    .gap(z(2.))
                    .rounded(crate::tokens::r2())
                    .bg(fill)
                    .children(seg),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(4.))
                    .child(field_label(t!("Summary"), cx))
                    .child(crate::page::soft(
                        Input::new(&self.title)
                            .disabled(busy)
                            .aria_label(t!("Summary")),
                        cx,
                    ))
                    .when_some(self.error_title.clone(), |d, e| {
                        d.child(alert("fb-title-error", e, cx))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(z(4.))
                    .child(field_label(t!("Details"), cx))
                    .child(Textarea::new(&self.details).disabled(busy))
                    .when_some(self.error_details.clone(), |d, e| {
                        d.child(alert("fb-details-error", e, cx))
                    }),
            )
            .children(attachments)
            .child(stars)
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
                            .child(t!("Include system details"))
                            .child(
                                div()
                                    .font_family(crate::terminal::mono(cx))
                                    .text_size(z(12.))
                                    .text_color(theme.muted_foreground)
                                    .child(if self.system {
                                        system
                                    } else {
                                        t!("Not included").into()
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
                        btn("fb-cancel", t!("Cancel"), Btn::Ghost, !busy, cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(FeedbackEvent::Close))),
                    )
                    .child(
                        btn(
                            "fb-send",
                            if busy {
                                t!("Sending…")
                            } else {
                                t!("Send feedback")
                            },
                            Btn::Primary,
                            !busy,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.send(cx))),
                    ),
            )
            // "Drop to attach" (`drop-veil`): shown while files are dragged over the dialog.
            .when(uploads, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(z(8.))
                        .left(z(8.))
                        .right(z(8.))
                        .bottom(z(8.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(crate::tokens::r3())
                        .bg(theme.popover.opacity(0.94))
                        .border_1()
                        .border_color(theme.muted_foreground.opacity(0.72))
                        .font_weight(FontWeight::MEDIUM)
                        .opacity(0.)
                        .group_drag_over::<ExternalPaths>("fb", |s| s.opacity(1.))
                        .child(t!("Drop to attach")),
                )
            })
            .children(viewer)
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
    fn a_picked_file_becomes_a_picture_or_says_why_not() {
        let dir = std::env::temp_dir().join(format!("wg-photo-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let p = dir.join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        };
        let notes = file("notes.png", b"hello");
        assert_eq!(
            read_photo(&notes).err().as_deref(),
            Some("That file is not a PNG, JPEG or WebP image.")
        );
        let broken = file("broken.png", b"\x89PNG\r\n\x1a\nnot really a png");
        assert_eq!(read_photo(&broken).err().as_deref(), Some(crop::UNREADABLE));
        assert!(read_photo(&dir.join("missing.png")).is_err());
        // The app's own icon (512 × 512 PNG): a picture, and a 256 × 256 JPEG once placed.
        let icon = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../build/icon.png");
        let (picture, preview) = read_photo(&icon).unwrap();
        assert_eq!((picture.width(), picture.height()), (512, 512));
        assert_eq!(wraithgrid_cloud::image_kind(&preview), Some("image/jpeg"));
        let jpeg = picture.crop_jpeg(Crop::default()).unwrap();
        assert_eq!(wraithgrid_cloud::image_kind(&jpeg), Some("image/jpeg"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn feedback_carries_system_details_only_when_asked() {
        let v = feedback_body("bug", " It broke ", " details ", 0, false);
        assert_eq!(v["title"], "It broke");
        assert_eq!(v["source"], "desktop");
        assert!(v.get("version").is_none());
        assert!(v.get("rating").is_none());
        let v = feedback_body("idea", "a", "b", 4, true);
        assert_eq!(v["version"], crate::runtime::APP_VERSION);
        assert_eq!(v["rating"], 4);
    }

    #[test]
    fn feedback_files_follow_the_rules() {
        const MB: u64 = 1024 * 1024;
        assert_eq!(file_problem("shot.PNG", 10, 0), None);
        assert_eq!(file_problem("notes.log", 10, 4), None);
        assert_eq!(
            file_problem("setup.exe", 10, 0).as_deref(),
            Some("setup.exe is not a supported type.")
        );
        assert_eq!(
            file_problem("", 10, 0).as_deref(),
            Some("That item is not a supported type.")
        );
        assert_eq!(
            file_problem("README", 10, 0).as_deref(),
            Some("README is not a supported type.")
        );
        assert_eq!(
            file_problem("a.txt", 0, 0).as_deref(),
            Some("a.txt is empty.")
        );
        assert_eq!(
            file_problem("big.zip", 6 * MB, 0).as_deref(),
            Some("big.zip is 6.0 MB. The limit is 5 MB.")
        );
        assert_eq!(file_problem("edge.zip", 5 * MB, 0), None);
        assert_eq!(
            file_problem("six.png", 10, 5).as_deref(),
            Some("You can attach up to 5 files.")
        );
        assert_eq!(feedback_kind("a.jpeg"), Some("image/jpeg"));
        assert_eq!(feedback_kind("a.log"), Some("text/plain"));
        assert_eq!(feedback_kind("a.exe"), None);
        assert!(is_image("image/gif") && !is_image("application/pdf"));
    }

    #[test]
    fn feedback_sizes_and_names_read_like_the_web_form() {
        assert_eq!(size_text(1), "1 KB");
        assert_eq!(size_text(1536), "2 KB");
        assert_eq!(size_text(1_048_575), "1024 KB");
        assert_eq!(size_text(1_572_864), "1.5 MB");
        assert_eq!(feedback_file_name("", "image/png", &[]), "screenshot-1.png");
        assert_eq!(
            feedback_file_name("image.png", "image/jpeg", &["screenshot-1.jpg"]),
            "screenshot-2.jpg"
        );
        assert_eq!(feedback_file_name("mine.png", "image/png", &[]), "mine.png");
        assert_eq!(feedback_file_name("", "text/plain", &[]), "");
        assert_eq!(
            file_uri_path("file:///tmp/a%20b.png"),
            Some(PathBuf::from("/tmp/a b.png"))
        );
        #[cfg(windows)]
        assert_eq!(
            file_uri_path("file:///C:/Users/a%20b.png"),
            Some(PathBuf::from("C:/Users/a b.png"))
        );
        assert_eq!(file_uri_path("/tmp/x"), None);
    }
}

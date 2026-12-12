//! Settings → Profile (`CloudAccountRow.tsx`): the signed-in Wraithgrid account, not the agent
//! CLIs' accounts. The name and picture are edited in the Edit profile dialog; the password
//! (email accounts) here; Sign out leaves the window at the sign-in gate.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use super::{faint, hair, set_row, small_button, z, SettingsEvent, SettingsLink, SettingsView};
use crate::profile::{photo, user_avatar, CloudUser, PasswordEvent, PasswordForm};

#[derive(Default)]
pub(super) struct ProfileState {
    password: Option<(Entity<PasswordForm>, Subscription)>,
    done: bool,
}

impl ProfileState {
    pub fn new(_: &mut Window, _: &mut App) -> Self {
        ProfileState::default()
    }
}

impl SettingsView {
    pub(super) fn profile_rows(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(cloud) = self.cloud.clone() else {
            return div().into_any_element();
        };
        let Some(user) = CloudUser::of(&cloud) else {
            return div().into_any_element();
        };
        let theme = cx.theme().clone();
        let image = photo(user.image.as_deref(), cx);
        let value = |text: String| {
            div()
                .text_size(z(13.5))
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let mut rows: Vec<AnyElement> = vec![
            set_row("Plan", None, false, false, value(user.plan_line()), cx),
            set_row(
                "Signs in with",
                None,
                false,
                false,
                value(user.providers_label()),
                cx,
            ),
        ];
        if user.has_password() {
            rows.push(match self.profile.password.as_ref() {
                Some((form, _)) => set_row("Password", None, false, true, form.clone(), cx),
                None => set_row(
                    "Password",
                    self.profile
                        .done
                        .then(|| "Changed. Your other computers were signed out.".into()),
                    false,
                    false,
                    small_button("change-password", "Change password", true, cx).on_click(
                        cx.listener(|this, _, window, cx| this.open_password(window, cx)),
                    ),
                    cx,
                ),
            });
        }
        rows.push(set_row(
            "Sign out",
            Some("Agent accounts on this computer keep their own logins.".into()),
            false,
            false,
            small_button("sign-out", "Sign out", true, cx).on_click(cx.listener(
                |this, _, _, cx| {
                    this.flush(cx);
                    cx.emit(SettingsEvent::Open(SettingsLink::SignOut))
                },
            )),
            cx,
        ));
        let hair = hair(cx);
        let _ = window;
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .pt(z(10.))
                    .pb(z(18.))
                    .flex()
                    .items_center()
                    .gap(z(16.))
                    .child(user_avatar(&user.name, image, 56., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(z(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(user.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(z(13.))
                                    .text_color(faint(cx))
                                    .child(user.email.clone()),
                            ),
                    )
                    .child(
                        small_button("edit-profile", "Edit profile", true, cx).on_click(
                            cx.listener(|_, _, _, cx| {
                                cx.emit(SettingsEvent::Open(SettingsLink::EditProfile))
                            }),
                        ),
                    ),
            )
            .children(
                rows.into_iter()
                    .map(|r| div().border_t_1().border_color(hair).child(r)),
            )
            .into_any_element()
    }

    fn open_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cloud) = self.cloud.clone() else {
            return;
        };
        let form = cx.new(|cx| PasswordForm::new(cloud, window, cx));
        let sub = cx.subscribe(&form, |this, _, e: &PasswordEvent, cx| {
            this.profile.done = matches!(e, PasswordEvent::Done);
            this.profile.password = None;
            cx.notify();
        });
        self.profile.password = Some((form, sub));
        self.profile.done = false;
        cx.notify();
    }
}

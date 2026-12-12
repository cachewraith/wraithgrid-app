//! The Wraithgrid account on the window side (`AccountSwitcher` in Sidebar.tsx, #174): the
//! footer shows who is signed in, its menu leads to the profile, Settings, feedback and Sign
//! out; Settings' Profile page and About lead here too.

use gpui_kit::*;

use super::menu::MenuItem;
use super::sidebar::{Act, Pal};
use super::{Modal, Shell};
use crate::profile::{
    photo, user_avatar, CloudUser, FeedbackDialog, FeedbackEvent, ProfileDialog, ProfileEvent,
};
use crate::settings::icons::{icon, PageIcon};
use crate::settings::SettingsLink;

/// What the account menu's own rows do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CloudAct {
    /// Settings → Profile.
    ProfilePage,
    EditProfile,
    Feedback,
    SignOut,
}

impl Shell {
    fn cloud_user(&self) -> Option<CloudUser> {
        CloudUser::of(&self.cloud)
    }

    /// The footer while signed in: the user's name and plan, in place of the agent account.
    pub(super) fn cloud_footer(&self) -> Option<(String, String)> {
        self.cloud_user().map(|u| (u.name.clone(), u.plan_line()))
    }

    /// The user's picture or letter, `size` CSS px.
    pub(super) fn cloud_avatar(&self, size: f32, cx: &mut App) -> Option<AnyElement> {
        let u = self.cloud_user()?;
        let image = photo(u.image.as_deref(), cx);
        Some(user_avatar(&u.name, image, size, cx))
    }

    /// The menu's first rows: the account itself (name, email and plan), then Edit profile.
    pub(super) fn cloud_menu_head(&self, p: &Pal, cx: &mut App) -> Vec<MenuItem<Act>> {
        let Some(u) = self.cloud_user() else {
            return vec![];
        };
        let avatar = self
            .cloud_avatar(26., cx)
            .unwrap_or_else(|| div().into_any_element());
        let who = self.cloud.user_name().unwrap_or_else(|| u.name.clone());
        vec![
            MenuItem {
                heading: Some("Wraithgrid account"),
                ..MenuItem::new(who, Act::Cloud(CloudAct::ProfilePage))
                    .sub(format!("{} · {}", u.email, u.plan_line()))
                    .icon(avatar)
            },
            MenuItem::new("Edit profile", Act::Cloud(CloudAct::EditProfile)).icon(icon(
                PageIcon::User,
                14.,
                p.mu,
                p.panel,
            )),
        ]
    }

    /// The menu's last rows: Send feedback, then Sign out with the email beside it.
    pub(super) fn cloud_menu_tail(&self, p: &Pal) -> Vec<MenuItem<Act>> {
        let mut items = vec![
            MenuItem::new("Send feedback", Act::Cloud(CloudAct::Feedback)).icon(icon(
                PageIcon::Feedback,
                14.,
                p.mu,
                p.panel,
            )),
        ];
        if let Some(u) = self.cloud_user() {
            items.push(MenuItem {
                divider: true,
                ..MenuItem::new("Sign out", Act::Cloud(CloudAct::SignOut))
                    .sub(u.email)
                    .icon(icon(PageIcon::Login, 14., p.mu, p.panel))
            });
        }
        items
    }

    pub(super) fn run_cloud_act(
        &mut self,
        act: CloudAct,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match act {
            CloudAct::ProfilePage => {
                self.open_settings(window, cx);
                if let Some(view) = self.settings_view.clone() {
                    view.update(cx, |v, cx| v.show_tab("profile", cx));
                }
            }
            CloudAct::EditProfile => self.open_profile(window, cx),
            CloudAct::Feedback => self.open_feedback(window, cx),
            CloudAct::SignOut => self.sign_out(cx),
        }
    }

    /// Where a Settings row leads.
    pub(super) fn open_settings_link(
        &mut self,
        link: SettingsLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match link {
            SettingsLink::Accounts => self.open_accounts(window, cx),
            SettingsLink::Mods => self.open_mods(window, cx),
            SettingsLink::Usage => self.open_usage(window, cx),
            SettingsLink::EditProfile => self.open_profile(window, cx),
            SettingsLink::Feedback => self.open_feedback(window, cx),
            SettingsLink::SignOut => self.sign_out(cx),
        }
    }

    /// Edit profile (`ProfileDialog`), over whatever is on screen.
    pub(super) fn open_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(user) = self.cloud_user() else {
            return;
        };
        let cloud = self.cloud.clone();
        let dialog = cx.new(|cx| ProfileDialog::new(cloud, user, window, cx));
        cx.subscribe_in(&dialog, window, |this, _, _: &ProfileEvent, window, cx| {
            this.close_modal(window, cx)
        })
        .detach();
        self.close_menus(cx);
        self.modal = Some(Modal::Account(dialog.into()));
        cx.notify();
    }

    /// Send feedback (`FeedbackDialog`); it works signed out too.
    pub(super) fn open_feedback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cloud = self.cloud.clone();
        let dialog = cx.new(|cx| FeedbackDialog::new(cloud, window, cx));
        cx.subscribe_in(&dialog, window, |this, _, _: &FeedbackEvent, window, cx| {
            this.close_modal(window, cx)
        })
        .detach();
        self.close_menus(cx);
        self.modal = Some(Modal::Account(dialog.into()));
        cx.notify();
    }

    /// Ends the session here and on the server, off the window's thread; the window then shows
    /// the sign-in gate (agents keep running underneath).
    pub(super) fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.close_menus(cx);
        self.drop_settings(cx);
        self.modal = None;
        let cloud = self.cloud.clone();
        let task = cx.background_spawn(async move { cloud.sign_out() });
        cx.spawn(async move |this, cx| {
            task.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }
}

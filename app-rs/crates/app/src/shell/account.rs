//! The Wraithgrid account on the window side (`AccountSwitcher` in Sidebar.tsx, #174): the
//! footer shows who is signed in, its menu leads to the profile, Settings, feedback and Sign
//! out; Settings' Profile page and About lead here too.

use gpui_kit::*;

use super::{Modal, Shell};
use crate::profile::{
    photo, user_avatar, CloudUser, FeedbackDialog, FeedbackEvent, FeedbackReport, ProfileDialog,
    ProfileEvent,
};
use crate::settings::SettingsLink;

/// What the account menu's own rows do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CloudAct {
    /// Settings → Profile.
    EditProfile,
    Feedback,
    SignOut,
}

impl Shell {
    pub(super) fn cloud_user(&self) -> Option<CloudUser> {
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

    pub(super) fn run_cloud_act(
        &mut self,
        act: CloudAct,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match act {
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
            SettingsLink::Plugins => self.show_plugins_page(window, cx),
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
        // Debug builds: `WRAITHGRID_PROFILE_PHOTO=<path>` takes that file as a dropped photo
        // (the crop step, or why it can't be one) once the dialog is up.
        if let Some(path) =
            std::env::var_os("WRAITHGRID_PROFILE_PHOTO").filter(|_| cfg!(debug_assertions))
        {
            let d = dialog.clone();
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1500))
                    .await;
                d.update(cx, |d, cx| d.take_photo_for_test(path.into(), cx));
            })
            .detach();
        }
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
        self.open_feedback_with(None, window, cx)
    }

    /// The form, filled in by "Report this" on a chat that stopped when `report` is set.
    pub(super) fn open_feedback_with(
        &mut self,
        report: Option<FeedbackReport>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cloud = self.cloud.clone();
        let dialog = cx.new(|cx| FeedbackDialog::new(cloud, report, window, cx));
        // Debug builds: `WRAITHGRID_FEEDBACK_ATTACH=<path>[:<path>…]` attaches files as a drop
        // does once the server said it takes them; `WRAITHGRID_FEEDBACK_CLIP=<png>` puts a
        // picture on the clipboard for a Ctrl+V test.
        if cfg!(debug_assertions) {
            if let Ok(png) = std::env::var("WRAITHGRID_FEEDBACK_CLIP") {
                if let Ok(bytes) = std::fs::read(png) {
                    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                        ImageFormat::Png,
                        bytes,
                    )));
                }
            }
            if let Ok(paths) = std::env::var("WRAITHGRID_FEEDBACK_ATTACH") {
                let paths: Vec<std::path::PathBuf> = std::env::split_paths(&paths).collect();
                let d = dialog.clone();
                cx.spawn(async move |_, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1500))
                        .await;
                    d.update(cx, |d, cx| d.add_paths(&paths, cx));
                })
                .detach();
            }
        }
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

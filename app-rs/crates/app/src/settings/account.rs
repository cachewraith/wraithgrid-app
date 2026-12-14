//! Settings → Profile (`CloudAccountRow.tsx`): the signed-in Wraithgrid account, not the agent
//! CLIs' accounts. The name and picture are edited in the Edit profile dialog; the password
//! (email accounts) here; Sign out leaves the window at the sign-in gate. Signed-in devices
//! (`CloudDevices.tsx`) lists the account's computers; another one can be signed out from here.

use std::collections::HashMap;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;

use super::screen::err_line;
use super::{
    faint, ghost_button, hair, set_row, small_button, z, SettingsEvent, SettingsLink, SettingsView,
};
use crate::a11y::A11y as _;
use crate::profile::{photo, user_avatar, CloudUser, PasswordEvent, PasswordForm};

#[derive(Default)]
pub(super) struct ProfileState {
    password: Option<(Entity<PasswordForm>, Subscription)>,
    done: bool,
    pub devices: Devices,
}

/// A computer signed in to the account (`CloudDevice`, `GET /v1/devices`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Device {
    id: String,
    name: String,
    #[serde(default)]
    platform: String,
    #[serde(default)]
    app_version: String,
    /// ISO time.
    #[serde(default)]
    last_seen_at: String,
}

/// The Signed-in devices row's state.
#[derive(Default)]
pub(super) struct Devices {
    /// Asked for since the Profile page was opened; cleared when another page opens.
    pub requested: bool,
    /// The list and when it came (ms), for "seen X ago".
    list: Option<(Vec<Device>, i64)>,
    error: Option<String>,
    /// The device whose Sign out waits for a confirm, and the one being signed out.
    asking: Option<String>,
    busy: Option<String>,
    /// A failed sign-out, under its device.
    problems: HashMap<String, String>,
}

/// `{ devices: [...] }` → the devices the answer could be read for.
fn parse_devices(v: &serde_json::Value) -> Vec<Device> {
    v["devices"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|d| serde_json::from_value(d.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// "seen just now", "seen 5m ago" (`ago` in lib/time.ts); empty for a time it can't read.
fn seen(iso: &str, now: i64) -> String {
    let Ok(then) = chrono::DateTime::parse_from_rfc3339(iso) else {
        return String::new();
    };
    let s = ((now - then.timestamp_millis()) / 1000).max(0);
    let ago = match s {
        0..=59 => return "seen just now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        86_400..=604_799 => format!("{}d", s / 86_400),
        _ => format!("{}w", s / 604_800),
    };
    format!("seen {ago} ago")
}

/// The line under a device's name: its system, app version and last sign of life.
fn device_line(d: &Device, now: i64) -> String {
    let platform = match d.platform.as_str() {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        other => other,
    };
    let mut parts = vec![
        platform.to_string(),
        format!("Wraithgrid {}", d.app_version),
    ];
    parts.push(seen(&d.last_seen_at, now));
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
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
        rows.push(self.devices_row(cx));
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

    /// Signed-in devices (`CloudDevices`): the list with this computer marked, a two-step
    /// Sign out for the others, Loading… / none / an error with Retry.
    fn devices_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.profile.devices.requested {
            // Opened afresh: no confirm or old sign-out error left from last time.
            self.profile.devices.asking = None;
            self.profile.devices.problems.clear();
            self.load_devices(cx);
        }
        let here = self.cloud.as_ref().and_then(|c| c.device_id());
        let d = &self.profile.devices;
        let desc = match (&d.error, &d.list) {
            (Some(_), _) => None,
            (None, None) => Some("Loading…"),
            (None, Some((l, _))) if !l.is_empty() => Some("Computers using this account."),
            (None, Some(_)) => Some("No computers are signed in."),
        };
        let control = if let Some(error) = d.error.clone() {
            // `.dev-err`: the error, Retry at the right.
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(z(12.))
                .child(err_line("devices-error", error, cx))
                .child(
                    small_button("devices-retry", "Retry", true, cx).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.profile.devices.error = None;
                            this.load_devices(cx);
                        },
                    )),
                )
                .into_any_element()
        } else if let Some((list, now)) = d.list.clone().filter(|(l, _)| !l.is_empty()) {
            let rows: Vec<AnyElement> = list
                .iter()
                .map(|dev| self.device_row(dev, here.as_deref() == Some(&dev.id), now, cx))
                .collect();
            div()
                .id("devices")
                .role(Role::List)
                .aria_label("Signed-in devices")
                .w_full()
                .flex()
                .flex_col()
                .children(rows)
                .into_any_element()
        } else {
            div().into_any_element()
        };
        set_row(
            "Signed-in devices",
            desc.map(Into::into),
            false,
            true,
            control,
            cx,
        )
    }

    /// `.dev`: the name (· This computer), its line or the confirm question, the buttons.
    fn device_row(&self, dev: &Device, here: bool, now: i64, cx: &mut Context<Self>) -> AnyElement {
        let d = &self.profile.devices;
        let asking = d.asking.as_deref() == Some(&dev.id);
        let busy = d.busy.as_deref() == Some(&dev.id);
        let problem = d.problems.get(&dev.id).cloned();
        let dens = crate::theme::density(cx);
        let theme = cx.theme().clone();
        let id = dev.id.clone();
        let line = if asking {
            "Sign it out? Wraithgrid there asks to sign in again.".to_string()
        } else {
            device_line(dev, now)
        };
        let buttons = if here {
            None
        } else if asking {
            let (cancel_id, confirm_id) = (id.clone(), id.clone());
            let danger = crate::page::danger_text(crate::page::pal(cx));
            let cancel = ghost_button(format!("dev-cancel-{id}"), "Cancel", cx)
                .when(busy, |b| b.opacity(0.45))
                .when(!busy, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        if this.profile.devices.asking.as_deref() == Some(&cancel_id) {
                            this.profile.devices.asking = None;
                        }
                        cx.notify();
                    }))
                });
            // `.btn.dng`.
            let confirm = div()
                .id(SharedString::from(format!("dev-confirm-{id}")))
                .a11y_button(format!("Confirm sign out of {}", dev.name))
                .h(z(30.))
                .px(z(13.))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .rounded(z(8.))
                .bg(theme.danger.opacity(0.14))
                .text_color(danger)
                .text_size(z(13.))
                .child("Sign out")
                .when(busy, |b| b.opacity(0.45))
                .when(!busy, |b| {
                    b.cursor_pointer()
                        .hover(|s| s.bg(theme.danger.opacity(0.22)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sign_out_device(confirm_id.clone(), cx)
                        }))
                });
            Some(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .child(cancel)
                    .child(confirm)
                    .into_any_element(),
            )
        } else {
            Some(
                small_button(format!("dev-sign-out-{id}"), "Sign out", true, cx)
                    .aria_label(format!("Sign out {}", dev.name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let d = &mut this.profile.devices;
                        d.asking = Some(id.clone());
                        d.problems.remove(&id);
                        cx.notify();
                    }))
                    .into_any_element(),
            )
        };
        div()
            .id(SharedString::from(format!("dev-{}", dev.id)))
            .role(Role::ListItem)
            .aria_label(dev.name.clone())
            .flex()
            .items_center()
            .gap(z(20.))
            .py(z(8. * dens))
            .border_t_1()
            .border_color(hair(cx))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .text_size(z(13.5))
                            .child(dev.name.clone())
                            .when(here, |t| {
                                t.child(
                                    div()
                                        .text_color(theme.muted_foreground)
                                        .child("\u{a0}· This computer"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(z(13.))
                            .line_height(relative(1.45))
                            .text_color(faint(cx))
                            .child(line),
                    )
                    .when_some(problem, |t, p| {
                        t.child(err_line(format!("dev-err-{}", dev.id), p, cx))
                    }),
            )
            .children(buttons)
            .into_any_element()
    }

    /// Asks the server for the account's devices (`cloud.devices()`).
    fn load_devices(&mut self, cx: &mut Context<Self>) {
        let Some(cloud) = self.cloud.clone() else {
            return;
        };
        self.profile.devices.requested = true;
        let task = cx.background_spawn(async move {
            let token = cloud
                .token()
                .ok_or_else(|| "Sign in to Wraithgrid first.".to_string())?;
            cloud
                .client
                .devices(&token)
                .map(|v| parse_devices(&v))
                .map_err(|e| e.message)
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                let d = &mut this.profile.devices;
                match r {
                    Ok(list) => {
                        d.error = None;
                        d.list = Some((list, crate::changes::now_ms()));
                    }
                    Err(e) => d.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Signs another computer out (its session ends on the server), then lists again: one
    /// gone already (signed out elsewhere) just drops from the new list.
    fn sign_out_device(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(cloud) = self.cloud.clone() else {
            return;
        };
        // This computer signs out with the Sign out row, which also forgets the session here.
        if cloud.device_id().as_deref() == Some(&id) {
            return;
        }
        self.profile.devices.busy = Some(id.clone());
        let target = id.clone();
        let task = cx.background_spawn(async move {
            let token = cloud
                .token()
                .ok_or_else(|| "Sign in to Wraithgrid first.".to_string())?;
            cloud
                .client
                .revoke_device(&token, &target)
                .map_err(|e| e.message)
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                let d = &mut this.profile.devices;
                d.busy = None;
                d.asking = None;
                if let Err(e) = r {
                    d.problems.insert(id, e);
                }
                this.load_devices(cx);
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{device_line, parse_devices, seen, Device};

    #[test]
    fn reads_the_device_list() {
        let v = serde_json::json!({ "devices": [
            { "id": "dev_1", "name": "thinkpad", "platform": "linux", "appVersion": "2.17.0",
              "lastSeenAt": "2026-12-14T10:00:00.000Z" },
            { "id": "dev_2" },
        ] });
        let list = parse_devices(&v);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].app_version, "2.17.0");
        assert!(parse_devices(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn says_when_a_device_was_seen() {
        let iso = "2026-12-14T10:00:00.000Z";
        let at = chrono::DateTime::parse_from_rfc3339(iso)
            .unwrap()
            .timestamp_millis();
        assert_eq!(seen(iso, at + 30_000), "seen just now");
        assert_eq!(seen(iso, at + 5 * 60_000), "seen 5m ago");
        assert_eq!(seen(iso, at + 3 * 3_600_000), "seen 3h ago");
        assert_eq!(seen(iso, at + 15 * 86_400_000), "seen 2w ago");
        assert_eq!(seen("yesterday", at), "");
        let dev = Device {
            id: "dev_1".into(),
            name: "mac".into(),
            platform: "macos".into(),
            app_version: "2.17.0".into(),
            last_seen_at: iso.into(),
        };
        assert_eq!(
            device_line(&dev, at + 2 * 86_400_000),
            "macOS · Wraithgrid 2.17.0 · seen 2d ago"
        );
    }
}

//! When a chat or terminal is done, needs you, or an account nears its limit (#193, #196;
//! the store's `maybeNotify` / `takeLimits`): its sound, then its popup, each as Settings →
//! Notifications has them (the kind's switch, quiet hours, background only). Also (#259): a
//! terminal agent that needs a sign-in (`notifyLogin`), a click on a notification showing its
//! pane or the update (2.16 `sys/notify.rs`).

use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use gpui_kit::*;
use wraithgrid_chat::ChatStatus;
use wraithgrid_core::prefs::{number, text};
use wraithgrid_usage::auto_switch::peak_use;
use wraithgrid_usage::model::AccountLimits;

use super::Shell;
use crate::sounds::{self, NotifyKind, SoundEvent};

/// A run shorter than this ending is not news (`NOTIFY_MIN_RUN_MS`).
const MIN_RUN: Duration = Duration::from_secs(8);

impl Shell {
    /// A pane finished or waits: the sound, then the popup, unless the user is looking at it.
    pub(super) fn alert(&mut self, pane_id: &str, kind: NotifyKind, cx: &mut Context<Self>) {
        let c = self.config();
        let Some((ws, pane)) = c
            .workspaces
            .iter()
            .find_map(|w| w.panes.iter().find(|p| p.id == pane_id).map(|p| (w, p)))
            .filter(|(_, p)| !p.shell)
        else {
            return;
        };
        let p = sounds::prefs(&c.settings.prefs);
        let now = sounds::local_minutes();
        if self.attending(pane_id) {
            // In view: no popup or note, but an approval is still heard (the agent waits).
            if kind == NotifyKind::Approval
                && sounds::may_sound(kind, c.settings.notify_panes, &p, now)
            {
                sounds::play(
                    text(&p, "notifySound"),
                    SoundEvent::Ask,
                    number(&p, "notifyVolume"),
                );
            }
            return;
        }
        // Looking at another chat: a note in the window as well, when Settings asks for one.
        if sounds::may_toast(kind, &p, now, self.in_front()) {
            let what = if kind == NotifyKind::Approval {
                t!("needs approval")
            } else {
                t!("is done")
            };
            let title = format!("{} {what}", super::pane_label(c, pane));
            let body = ws.name.clone();
            self.toast_in_front(pane_id, title, body, cx);
        }
        let c = self.config();
        let on = c.settings.notify_panes;
        if !sounds::may_sound(kind, on, &p, now) {
            return;
        }
        let event = if kind == NotifyKind::Finished {
            SoundEvent::Done
        } else {
            SoundEvent::Ask
        };
        sounds::play(text(&p, "notifySound"), event, number(&p, "notifyVolume"));
        if sounds::may_notify(kind, on, &p, now, self.in_front()) {
            self.notify_pane(pane_id, kind, cx);
        }
    }

    /// A chat's status changed: a run of real work ended, or it waits for an approval.
    pub(super) fn chat_status_alert(
        &mut self,
        pane_id: &str,
        from: Option<ChatStatus>,
        to: ChatStatus,
        cx: &mut Context<Self>,
    ) {
        self.tell_plugins(pane_id, from, to, cx);
        let working =
            |s: Option<ChatStatus>| matches!(s, Some(ChatStatus::Running | ChatStatus::Background));
        if working(Some(to)) {
            if !working(from) {
                self.chat_since.insert(pane_id.to_string(), Instant::now());
            }
            return;
        }
        let since = self.chat_since.remove(pane_id);
        match to {
            ChatStatus::Approval if from != Some(ChatStatus::Approval) => {
                self.alert(pane_id, NotifyKind::Approval, cx)
            }
            ChatStatus::Idle if working(from) && since.is_some_and(|t| t.elapsed() >= MIN_RUN) => {
                self.alert(pane_id, NotifyKind::Finished, cx)
            }
            _ => {}
        }
    }

    /// New limit readings: an account that went past Settings' "warn at" is heard once.
    pub(super) fn limit_alerts(
        &mut self,
        next: &BTreeMap<String, AccountLimits>,
        cx: &mut Context<Self>,
    ) {
        let p = sounds::prefs(&self.config().settings.prefs);
        let warn_at = number(&p, "warnAt");
        let at = wraithgrid_usage::now_ms();
        let minutes = sounds::local_minutes();
        for (id, l) in next {
            let c = self.config();
            // A first reading says nothing new: the app just started.
            let Some(before) = peak_use(self.limits.get(id).as_ref(), at).map(|u| u.pct) else {
                continue;
            };
            let after = peak_use(Some(l), at).map(|u| u.pct);
            if !sounds::crossed_limit(Some(before), after, warn_at) {
                continue;
            }
            let Some(account) = c.account(id) else {
                continue;
            };
            let Some(pane) = c
                .workspaces
                .iter()
                .flat_map(|w| &w.panes)
                .find(|p| p.account_id.as_deref() == Some(id.as_str()))
            else {
                continue;
            };
            let title = t!(
                "{name} is at {after}%",
                name = account.name,
                after = after.unwrap_or(0)
            );
            if sounds::may_toast(NotifyKind::Limit, &p, minutes, self.in_front())
                && !self.attending(&pane.id)
            {
                let pane = pane.id.clone();
                self.toast_in_front(
                    &pane,
                    title.clone(),
                    t!("It nears one of its limits.").into(),
                    cx,
                );
            }
            let c = self.config();
            let on = c.settings.notify_panes;
            if !sounds::may_sound(NotifyKind::Limit, on, &p, minutes) {
                continue;
            }
            sounds::play(
                text(&p, "notifySound"),
                SoundEvent::Limit,
                number(&p, "notifyVolume"),
            );
            if sounds::may_notify(NotifyKind::Limit, on, &p, minutes, self.in_front()) {
                cx.show_system_notification(SystemNotification {
                    tag: format!("limit-{id}").into(),
                    title: title.into(),
                    body: t!("It nears one of its limits.").into(),
                    actions: vec![],
                });
            }
        }
    }
}

/// What the alerts remember between polls (#259).
#[derive(Default)]
pub(super) struct Notices {
    /// Panes waiting on a sign-in at the last poll: a pane is told about once per wait.
    login: HashSet<String>,
    /// A notification clicked while there was no window: the pane to show once it opens.
    reveal: Option<String>,
    /// A `wraithgrid://` link a launch brought while there was no window (links.rs).
    pub(super) link: Option<String>,
    /// Started in the tray (`startInTray`) and not opened yet: it stays with nothing running.
    pub(super) tray_waiting: bool,
}

/// A pane's notification tag: a click on it shows the pane.
pub(super) fn pane_tag(pane_id: &str) -> String {
    format!("pane:{pane_id}")
}

/// What a click on one of the app's notifications shows, from its tag.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum NoticeTarget {
    Pane(String),
    /// An account near its limit: its first pane.
    Account(String),
    /// A newer version: the update bar comes back (Later undone).
    Update,
    /// Anything else (a scheduled run): the window only.
    Window,
}

pub(super) fn notice_target(tag: &str) -> NoticeTarget {
    if let Some(id) = tag.strip_prefix("pane:").filter(|id| !id.is_empty()) {
        NoticeTarget::Pane(id.to_string())
    } else if let Some(id) = tag.strip_prefix("limit-").filter(|id| !id.is_empty()) {
        NoticeTarget::Account(id.to_string())
    } else if tag == super::bots::NOTICE || tag == super::plugins::NOTICE {
        NoticeTarget::Pane(tag.to_string())
    } else if tag == "update" {
        NoticeTarget::Update
    } else {
        NoticeTarget::Window
    }
}

impl Shell {
    /// Clicks on the app's notifications, from now on (one handler for the app).
    pub fn listen_for_notice_clicks(&mut self, cx: &mut Context<Self>) {
        let lead = self.lead();
        cx.on_system_notification_response(move |r, cx| {
            if let Some(shell) = lead.upgrade() {
                shell.update(cx, |this, cx| this.notice_clicked(&r.tag, cx));
            }
        });
    }

    /// A notification was clicked: the window comes back (from the tray too) and shows what
    /// it was about.
    fn notice_clicked(&mut self, tag: &str, cx: &mut Context<Self>) {
        let pane = match notice_target(tag) {
            NoticeTarget::Pane(id) => Some(id),
            NoticeTarget::Account(account) => self
                .config()
                .workspaces
                .iter()
                .flat_map(|w| &w.panes)
                .find(|p| p.account_id.as_deref() == Some(account.as_str()))
                .map(|p| p.id.clone()),
            NoticeTarget::Update => {
                self.clear_update_later();
                None
            }
            NoticeTarget::Window => None,
        };
        let had_window = !self.in_tray() && !self.notices.read().tray_waiting;
        self.bring_window_back(cx);
        let Some(pane) = pane else {
            return cx.notify();
        };
        if !had_window {
            // Shown once the window is attached (`take_reveal`).
            self.notices.write().reveal = Some(pane);
            return;
        }
        let lead = self.lead();
        cx.defer(move |cx| {
            if let Some((shell, w)) = lead.holding(&pane).open() {
                let _ = w.update(cx, |_, window, cx| {
                    window.activate_window();
                    shell.update(cx, |this, cx| this.reveal_pane(&pane, window, cx))
                });
            }
        });
    }

    /// The pane a click asked for while the window was closed, once there is one again.
    pub(super) fn take_reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.notices.write().reveal.take();
        if let Some(pane) = pane {
            self.reveal_pane(&pane, window, cx);
        }
    }

    fn reveal_pane(&mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>) {
        if pane == super::bots::NOTICE {
            return self.show_bots_page(window, cx);
        }
        if pane == super::plugins::NOTICE {
            return self.show_plugins_page(window, cx);
        }
        let ws = self
            .config()
            .workspaces
            .iter()
            .find(|w| w.panes.iter().any(|p| p.id == pane))
            .map(|w| w.id.clone());
        if let Some(ws) = ws {
            self.reveal_chat(&ws, pane, window, cx);
        }
    }

    /// `notifyLogin`: a terminal agent whose account is signed out, once each time it starts
    /// waiting (`maybeNotify`'s `login`).
    pub(super) fn login_alerts(&mut self, cx: &mut Context<Self>) {
        let waiting: HashSet<String> = self
            .pane_statuses()
            .into_iter()
            .filter(|(_, s)| *s == "login")
            .map(|(id, _)| id)
            .collect();
        let fresh: Vec<String> = waiting
            .difference(&self.notices.read().login)
            .cloned()
            .collect();
        self.notices.write().login = waiting;
        for id in fresh {
            self.alert(&id, NotifyKind::Login, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{notice_target, pane_tag, NoticeTarget};

    #[test]
    fn a_click_shows_what_the_notification_was_about() {
        assert_eq!(
            notice_target(&pane_tag("p-12")),
            NoticeTarget::Pane("p-12".into())
        );
        assert_eq!(
            notice_target("limit-a1"),
            NoticeTarget::Account("a1".into())
        );
        assert_eq!(notice_target("update"), NoticeTarget::Update);
        assert_eq!(notice_target("run-job1"), NoticeTarget::Window);
        assert_eq!(notice_target("pane:"), NoticeTarget::Window);
        assert_eq!(notice_target(""), NoticeTarget::Window);
    }
}

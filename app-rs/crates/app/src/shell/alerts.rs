//! When a chat or terminal is done, needs you, or an account nears its limit (#193, #196;
//! the store's `maybeNotify` / `takeLimits`): its sound, then its popup, each as Settings →
//! Notifications has them (the kind's switch, quiet hours, background only).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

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
        if self.attending(pane_id) {
            return;
        }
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
        // Looking at another chat: a note in the window as well, when Settings asks for one.
        if sounds::may_toast(kind, &p, now, self.window_active) {
            let what = if kind == NotifyKind::Approval {
                "needs approval"
            } else {
                "is done"
            };
            let title = format!("{} {what}", super::pane_label(c, pane));
            let body = ws.name.clone();
            self.show_toast(pane_id, title, body, cx);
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
        if sounds::may_notify(kind, on, &p, now, self.window_active) {
            self.notify_pane(pane_id, kind == NotifyKind::Approval, cx);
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
            let Some(before) = peak_use(self.limits.get(id), at).map(|u| u.pct) else {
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
            let title = format!("{} is at {}%", account.name, after.unwrap_or(0));
            if sounds::may_toast(NotifyKind::Limit, &p, minutes, self.window_active)
                && !self.attending(&pane.id)
            {
                let pane = pane.id.clone();
                self.show_toast(
                    &pane,
                    title.clone(),
                    "It nears one of its limits.".into(),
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
            if sounds::may_notify(NotifyKind::Limit, on, &p, minutes, self.window_active) {
                cx.show_system_notification(SystemNotification {
                    tag: format!("limit-{id}").into(),
                    title: title.into(),
                    body: "It nears one of its limits.".into(),
                    actions: vec![],
                });
            }
        }
    }
}

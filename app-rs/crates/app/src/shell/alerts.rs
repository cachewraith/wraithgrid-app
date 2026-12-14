//! When a chat or terminal is done, needs you, or an account nears its limit (#193, #196;
//! the store's `maybeNotify` / `takeLimits`): its sound, then its popup, each as Settings →
//! Notifications has them (the kind's switch, quiet hours, background only). Also (#259): a
//! terminal agent that needs a sign-in (`notifyLogin`), a click on a notification showing its
//! pane or the update (2.16 `sys/notify.rs`), and a terminal's bell (`termBell`).

use std::collections::{BTreeMap, HashMap, HashSet};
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

/// What the alerts remember between polls (#259).
#[derive(Default)]
pub(super) struct Notices {
    /// Panes waiting on a sign-in at the last poll: a pane is told about once per wait.
    login: HashSet<String>,
    /// A notification clicked while there was no window: the pane to show once it opens.
    reveal: Option<String>,
    /// Started in the tray (`startInTray`) and not opened yet: it stays with nothing running.
    pub(super) tray_waiting: bool,
    /// Each terminal's bell: how often it flashed (each flash animates once), when it last rang.
    bells: HashMap<String, (u32, Instant)>,
}

/// A bell again this soon after the last is not heard or flashed again (a program printing
/// BEL in a loop would otherwise beep without end).
const BELL_GAP: Duration = Duration::from_millis(200);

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
    } else if tag == "update" {
        NoticeTarget::Update
    } else {
        NoticeTarget::Window
    }
}

impl Shell {
    /// Clicks on the app's notifications, from now on (one handler for the app).
    pub fn listen_for_notice_clicks(&mut self, cx: &mut Context<Self>) {
        let shell = cx.entity().downgrade();
        cx.on_system_notification_response(move |r, cx| {
            let _ = shell.update(cx, |this, cx| this.notice_clicked(&r.tag, cx));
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
        let had_window = !self.in_tray() && !self.notices.tray_waiting;
        self.bring_window_back(cx);
        let Some(pane) = pane else {
            return cx.notify();
        };
        if !had_window {
            // Shown once the window is attached (`take_reveal`).
            self.notices.reveal = Some(pane);
            return;
        }
        let shell = cx.entity();
        cx.defer(move |cx| {
            if let Some(w) = cx.windows().first().copied() {
                let _ = w.update(cx, |_, window, cx| {
                    shell.update(cx, |this, cx| this.reveal_pane(&pane, window, cx))
                });
            }
        });
    }

    /// The pane a click asked for while the window was closed, once there is one again.
    pub(super) fn take_reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.notices.reveal.take() {
            self.reveal_pane(&pane, window, cx);
        }
    }

    fn reveal_pane(&mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>) {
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
        let fresh: Vec<String> = waiting.difference(&self.notices.login).cloned().collect();
        self.notices.login = waiting;
        for id in fresh {
            self.alert(&id, NotifyKind::Login, cx);
        }
    }

    /// A terminal rang its bell: Settings → Terminal → Bell says whether it flashes or beeps.
    pub(super) fn term_bell(&mut self, pane_id: &str, cx: &mut Context<Self>) {
        let action = sounds::bell_action(&sounds::prefs(&self.config().settings.prefs));
        if action == sounds::BellAction::Nothing {
            return;
        }
        let now = Instant::now();
        let (count, at) = self
            .notices
            .bells
            .entry(pane_id.to_string())
            .or_insert((0, now - BELL_GAP));
        if now.duration_since(*at) < BELL_GAP {
            return;
        }
        *at = now;
        if action == sounds::BellAction::Sound {
            sounds::play("soft", SoundEvent::Done, 60);
        } else {
            *count += 1;
            cx.notify();
        }
    }

    /// The visual bell (`host.animate([{ opacity: 0.45 }, { opacity: 1 }], 160)`): the
    /// terminal dims and comes back, once per ring.
    pub(super) fn bell_flash(&self, pane_id: &str, el: Div) -> AnyElement {
        match self.notices.bells.get(pane_id) {
            Some((n, _)) if *n > 0 => crate::motion::animate(
                el,
                SharedString::from(format!("bell-{pane_id}-{n}")),
                160,
                |t| t,
                |d, t| d.opacity(0.45 + 0.55 * t),
            ),
            _ => el.into_any_element(),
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

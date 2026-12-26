//! What the live checks found (#224, 2.16 `LiveBars.tsx`, `lib/live-alerts.ts`): at the top of
//! the main area one plain row each for "this version is no longer supported" (a 6px warn dot),
//! a newer version (`update_bar.rs`) and an important announcement; update and info
//! announcements are quiet notes in the window's corner ("Notes from Wraithgrid"). The checks
//! (`core::live`): at start, every 30 minutes and when the window comes to the front at most
//! every 10 (battery doubles both): the update check, the server's `minAppVersion` and, signed
//! in, this user's announcements. Seen ids are kept per user in `announcements-seen.json`.

use crate::tokens::cpx;
use std::path::PathBuf;
use wraithgrid_i18n::t;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::live::{self, Announcement, Trigger};

use super::icons::z;
use super::sidebar::{pal, Pal};
use super::{ui_btn, BtnKind, Shell, UpdateState};
use crate::a11y::A11y as _;

/// Below this main-area width the rows drop their detail (`@container main (max-width: 640px)`).
const NARROW_MAIN: f32 = 640.;
/// Corner notes kept at once.
const MAX_NOTES: usize = 3;

#[derive(Default)]
pub(super) struct Live {
    /// When the last round started (ms).
    last: Option<i64>,
    /// The server's minimum version, when this one is older.
    unsupported: Option<String>,
    /// Important announcements not dismissed: the first is a row.
    important: Vec<Announcement>,
    /// Update and info announcements: a note each in the corner until closed.
    notes: Vec<Announcement>,
    _round: Option<Task<()>>,
}

fn seen_file() -> PathBuf {
    wraithgrid_core::paths::current_user_data_dir().join("announcements-seen.json")
}

/// One `.live-bar` row: what it says, and how it is named for screen readers.
pub(super) struct Row {
    pub id: &'static str,
    pub label: &'static str,
    /// Changes when the row is about something else, so it fades in again.
    pub key: String,
    pub warn: bool,
    pub title: String,
    pub detail: Option<String>,
}

/// `.live-bar`: 38px, the words then the buttons, a hairline under it; fades in and rises 4px
/// (`ui-view-in`). A warn row starts with a 6px `--warn` dot.
pub(super) fn live_row(row: Row, buttons: Vec<AnyElement>, p: &Pal) -> AnyElement {
    let el = div()
        .id(row.id)
        .role(if row.warn { Role::Alert } else { Role::Region })
        .aria_label(row.label)
        .flex_none()
        .flex()
        .items_center()
        .gap(z(8.))
        .min_h(z(38.))
        .pl(z(14.))
        .pr(z(10.))
        .py(z(4.))
        .border_b_1()
        .border_color(p.line)
        .text_size(z(13.))
        .text_color(p.mu)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .items_baseline()
                .gap(z(10.))
                .whitespace_nowrap()
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .text_color(p.tx)
                        .when(row.warn, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .size(z(6.))
                                    .mr(z(8.))
                                    .rounded_full()
                                    .bg(p.warn),
                            )
                        })
                        .child(row.title),
                )
                .when_some(row.detail, |d, l| {
                    d.child(div().min_w(px(0.)).truncate().child(l))
                }),
        )
        .children(buttons);
    crate::motion::rise(
        el,
        SharedString::from(format!("live-in-{}", row.key)),
        180,
        4.,
        crate::motion::ui_ease(),
    )
}

impl Shell {
    /// One round of the live checks when `trigger` makes one due (`live::due`).
    pub(super) fn live_round(&mut self, trigger: Trigger, cx: &mut Context<Self>) {
        if self.blocked.is_some() {
            return;
        }
        let activity =
            wraithgrid_core::prefs::text(&self.config().settings.prefs, "activity").to_string();
        let now = wraithgrid_usage::now_ms();
        if !live::due(trigger, self.alerts.read().live.last, now, &activity) {
            return;
        }
        self.alerts.write().live.last = Some(now);
        // At start the launch check has just run (`check_updates_on_launch`).
        if trigger != Trigger::Start {
            self.live_update_check(cx);
        }
        let cloud = self.cloud.clone();
        let user = cloud
            .user()
            .and_then(|u| u["id"].as_str().map(str::to_owned));
        let this = self.lead();
        self.alerts.write().live._round = Some(cx.spawn(async move |_, cx| {
            let (min, sorted) = cx
                .background_spawn(async move {
                    let min = cloud
                        .client
                        .config()
                        .ok()
                        .and_then(|c| wraithgrid_cloud::min_app_version(&c));
                    let sorted = cloud.token().zip(user).and_then(|(token, user)| {
                        let answer = cloud.client.announcements(&token).ok()?;
                        let list: Vec<Announcement> =
                            wraithgrid_cloud::parse_announcements(&answer)
                                .iter()
                                .filter_map(Announcement::from_value)
                                .collect();
                        let file = seen_file();
                        let seen = live::read_seen(&file, &user);
                        let sort = live::sort_announcements(
                            &list,
                            seen.as_ref(),
                            wraithgrid_usage::now_ms(),
                        );
                        live::mark_seen(&file, &user, &sort.seen);
                        Some(sort)
                    });
                    (min, sorted)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let mut alerts = this.alerts.write();
                let l = &mut alerts.live;
                l.unsupported = min.filter(|m| live::below_min(crate::runtime::APP_VERSION, m));
                let mut newest = None;
                if let Some(sort) = sorted {
                    l.important = sort.important;
                    newest = sort.notes.first().cloned();
                    // New notes first, the newest 3 kept (`liveAnnouncements`).
                    let mut notes: Vec<Announcement> = sort
                        .notes
                        .into_iter()
                        .filter(|n| !l.notes.iter().any(|x| x.id == n.id))
                        .collect();
                    notes.append(&mut l.notes);
                    notes.truncate(MAX_NOTES);
                    l.notes = notes;
                }
                drop(alerts);
                // One notification per round, for the newest new note, as Update alerts, the
                // window and the quiet hours allow (`alertPlan`, #259).
                let prefs = crate::sounds::prefs(&this.config().settings.prefs);
                let may = crate::sounds::may_notify_update(
                    &prefs,
                    crate::sounds::local_minutes(),
                    this.in_front(),
                );
                if let (Some(a), true) = (newest, may) {
                    let (title, body) = live::announcement_notice(&a);
                    cx.show_system_notification(SystemNotification {
                        tag: "note".into(),
                        title: title.into(),
                        body: body.into(),
                        actions: vec![],
                    });
                }
                cx.notify();
            });
        }));
    }

    /// Dismiss: the row or note goes, and stays gone for this user.
    fn dismiss_announcement(&mut self, id: &str, cx: &mut Context<Self>) {
        {
            let l = &mut self.alerts.write().live;
            l.important.retain(|a| a.id != id);
            l.notes.retain(|a| a.id != id);
        }
        if let Some(user) = self
            .cloud
            .user()
            .and_then(|u| u["id"].as_str().map(str::to_owned))
        {
            let id = id.to_string();
            cx.background_spawn(async move { live::mark_seen(&seen_file(), &user, &[id]) })
                .detach();
        }
        cx.notify();
    }

    /// `UnsupportedRow`: update to the newest known version (else the minimum), What's new.
    fn unsupported_row(&mut self, narrow: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let min = self.alerts.read().live.unsupported.clone()?;
        let latest = match &*self.update.read() {
            UpdateState::Available(r)
            | UpdateState::Ready { release: r, .. }
            | UpdateState::Failed { release: r, .. } => Some(r.version.clone()),
            UpdateState::Downloading { version, .. } | UpdateState::Installing(version) => {
                Some(version.clone())
            }
            _ => None,
        };
        let target = latest.unwrap_or_else(|| min.clone());
        let p = pal(cx);
        let (line, mut buttons) = self.update_action(Some(min), cx);
        buttons.push(
            ui_btn("unsup-whats-new", BtnKind::Ghost, &p)
                .h(z(26.))
                .px(z(10.))
                .text_size(z(12.))
                .tab_ring(p.acct)
                .a11y_button(t!("What’s new"))
                .child(t!("What’s new"))
                .on_click(cx.listener(|this, _, window, cx| this.show_updates(window, cx)))
                .into_any_element(),
        );
        Some(live_row(
            Row {
                id: "live-unsupported",
                label: t!("This version is no longer supported"),
                key: format!("unsup-{target}"),
                warn: true,
                title: t!(
                    "This version is no longer supported. Update to {target}",
                    target = target
                ),
                detail: line.filter(|_| !narrow),
            },
            buttons,
            &p,
        ))
    }

    /// `AnnouncementRow`: the first important announcement, Open (its https link), Dismiss.
    fn announcement_row(&mut self, narrow: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.alerts.read().live.important.first().cloned()?;
        let p = pal(cx);
        let sm = |b: Stateful<Div>| b.tab_ring(p.acct);
        let mut text = [a.title.clone(), a.body.clone()]
            .into_iter()
            .filter(|t| !t.is_empty());
        let title = text.next().unwrap_or_default();
        let detail = text
            .next()
            .map(|b| b.split_whitespace().collect::<Vec<_>>().join(" "));
        let mut buttons = vec![];
        if let Some(url) = a.url.clone() {
            buttons.push(
                sm(ui_btn("ann-open", BtnKind::Plain, &p))
                    .a11y_button(t!("Open"))
                    .child(t!("Open"))
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .into_any_element(),
            );
        }
        let id = a.id.clone();
        buttons.push(
            sm(ui_btn("ann-dismiss", BtnKind::Ghost, &p))
                .a11y_button(t!("Dismiss"))
                .child(t!("Dismiss"))
                .on_click(cx.listener(move |this, _, _, cx| this.dismiss_announcement(&id, cx)))
                .into_any_element(),
        );
        Some(live_row(
            Row {
                id: "live-announcement",
                label: t!("Announcement"),
                key: format!("ann-{}", a.id),
                warn: false,
                title,
                detail: detail.filter(|_| !narrow),
            },
            buttons,
            &p,
        ))
    }

    /// `LiveBars` over the grid (unsupported or update, then an announcement) and `LiveNotes`
    /// in the corner; None when there is nothing to say.
    pub(super) fn live_bars(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ensure_update_checks(cx);
        self.fake_update();
        // The main area's width: the window less the sidebar (or its rail) and the gaps.
        let narrow = self.main_width(window) <= NARROW_MAIN;
        let first = if self.alerts.read().live.unsupported.is_some() {
            self.unsupported_row(narrow, cx)
        } else {
            self.update_row(narrow, cx)
        };
        let rows: Vec<AnyElement> = first
            .into_iter()
            .chain(self.announcement_row(narrow, cx))
            .collect();
        let notes = self.live_notes(window, cx);
        if rows.is_empty() && notes.is_none() {
            return None;
        }
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .when(!rows.is_empty(), |d| d.mb(z(super::PANEL_GAP)))
                .children(rows)
                .children(notes)
                .into_any_element(),
        )
    }

    /// `.live-notes`: one card 18px from the right, 132px up, `min(320px, 100vw - 28px)` wide;
    /// a note per row on hairlines: title (or "Wraithgrid"), ×, the body (4 lines), Open.
    fn live_notes(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.alerts.read().live.notes.is_empty() {
            return None;
        }
        let p = pal(cx);
        let hair = p.tx.opacity(0.08);
        let zoom = self.config().settings.ui_zoom as f32;
        let viewport = window.viewport_size();
        let w = (320. * zoom).min(f32::from(viewport.width) - 28.);
        let notes = self.alerts.read().live.notes.clone();
        let rows = notes.iter().enumerate().map(|(i, a)| {
            let id = a.id.clone();
            let title = if a.title.is_empty() {
                "Wraithgrid".to_string()
            } else {
                a.title.clone()
            };
            let row = div()
                .flex()
                .flex_col()
                .gap(cpx(2.))
                .min_w_0()
                .pl(z(14.))
                .pr(z(8.))
                .pt(z(8.))
                .pb(z(9.))
                .text_size(z(13.))
                .text_color(p.tx)
                .when(i > 0, |d| d.border_t_1().border_color(hair))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(z(6.))
                        .min_w_0()
                        .child(div().flex_1().min_w_0().truncate().child(title))
                        .child(
                            div()
                                .id(SharedString::from(format!("live-note-x-{id}")))
                                .a11y_button(t!("Dismiss"))
                                .tab_ring(p.acct)
                                .flex_none()
                                .size(z(24.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(crate::tokens::r2())
                                .text_size(z(16.))
                                .text_color(p.mu)
                                .cursor_pointer()
                                .child(crate::motion::glow(None, p.hover, crate::tokens::r2()))
                                .hover(|d| d.text_color(p.tx))
                                .tooltip(|window, cx| {
                                    crate::tooltip::tip(t!("Dismiss")).build(window, cx)
                                })
                                .child("×")
                                .on_click(cx.listener({
                                    let id = id.clone();
                                    move |this, _, _, cx| this.dismiss_announcement(&id, cx)
                                })),
                        ),
                )
                .when(!a.body.is_empty(), |d| {
                    d.child(
                        div()
                            .pr(z(6.))
                            .text_size(z(12.))
                            .text_color(p.mu)
                            .line_clamp(4)
                            .child(a.body.clone()),
                    )
                })
                .when_some(a.url.clone(), |d, url| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("live-note-open-{id}")))
                            .a11y_button(t!("Open"))
                            .tab_ring(p.acct)
                            .self_start()
                            .mt(cpx(2.))
                            .text_size(z(12.))
                            .text_color(p.acct)
                            .underline()
                            .cursor_pointer()
                            .child(t!("Open"))
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    )
                });
            // `undo-in` over `--ui-time`: it fades in from 4px up.
            crate::motion::rise(
                row,
                SharedString::from(format!("live-note-in-{id}")),
                180,
                -4.,
                crate::motion::ui_ease(),
            )
        });
        let card = div()
            .id("live-notes")
            .role(Role::Status)
            .aria_label(t!("Notes from Wraithgrid"))
            .occlude()
            .w(px(w))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r2())
            .bg(p.panel)
            .shadow(crate::page::pop_shadow(cx))
            .overflow_hidden()
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(point(
                        viewport.width - px(18. * zoom + w),
                        viewport.height - px(132. * zoom),
                    ))
                    .anchor(Anchor::BottomLeft)
                    .child(card),
            )
            .with_priority(5)
            .into_any_element(),
        )
    }
}

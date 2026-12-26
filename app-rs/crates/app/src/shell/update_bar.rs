//! The update bar (2.16, `LiveBars.tsx` UpdateRow, `.live-bar` in ui.css): one plain row at the
//! top of the main area, "Wraithgrid X is ready", with Update now (or Download where the build
//! can't update itself), What's new and Later. While it downloads or installs it says so in
//! the same row; otherwise the release's headline. Later hides it for that version for a day
//! (or until the next launch); Settings → Updates → Update alerts `off` hides it. Text only;
//! color marks nothing here. The other rows and the live checks are in `live_bars.rs`.

use std::time::Duration;
use wraithgrid_i18n::t;

use gpui_kit::*;
use wraithgrid_core::live::Trigger;
use wraithgrid_core::update;

use super::live_bars::{live_row, Live, Row};
use super::{sidebar::pal, ui_btn, BtnKind, Shell, UpdateState};
use crate::a11y::A11y as _;

/// Later hides the bar this long (or until the next launch).
const LATER_MS: i64 = 24 * 60 * 60 * 1000;
/// The live checks' timer (`live::EVERY_MS`; `live::due` doubles the wait on battery).
const CHECK_EVERY: Duration = Duration::from_millis(wraithgrid_core::live::EVERY_MS as u64);
/// Where Download goes when no release has been found yet (`LATEST_RELEASE_URL`).
const LATEST_RELEASE_URL: &str = "https://github.com/cachewraith/wraithgrid/releases/latest";

#[derive(Default)]
pub(super) struct UpdateBar {
    /// Later: this version, hidden until then (ms).
    later: Option<(String, i64)>,
    _check: Option<Task<()>>,
    /// The minimum version and the announcements (#224).
    pub(super) live: Live,
}

/// The version the bar is about, from where the updater is; None: nothing to say.
fn bar_version(state: &UpdateState) -> Option<String> {
    match state {
        UpdateState::Available(r)
        | UpdateState::Ready { release: r, .. }
        | UpdateState::Failed { release: r, .. } => Some(r.version.clone()),
        UpdateState::Downloading { version, .. } | UpdateState::Installing(version) => {
            Some(version.clone())
        }
        UpdateState::Idle | UpdateState::Checking | UpdateState::Current(_) => None,
        UpdateState::Error(_) => None,
    }
}

/// Later still holds for `version` at `now`.
fn later_holds(later: &Option<(String, i64)>, version: &str, now: i64) -> bool {
    later
        .as_ref()
        .is_some_and(|(v, until)| v == version && now < *until)
}

/// `downloadUrl`: the release page of `version`, the latest one when it isn't known.
fn download_url(version: Option<&str>) -> String {
    match version {
        Some(v) => update::release_page_url(&format!("v{}", v.trim_start_matches('v'))),
        None => LATEST_RELEASE_URL.to_string(),
    }
}

impl Shell {
    /// The live checks' timer, started once the window draws, with the first round.
    pub(super) fn ensure_update_checks(&mut self, cx: &mut Context<Self>) {
        if self.alerts.read()._check.is_some() || self.blocked.is_some() {
            return;
        }
        let this = self.lead();
        self.alerts.write()._check = Some(cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(CHECK_EVERY).await;
            let gone = this
                .update(cx, |this, cx| this.live_round(Trigger::Timer, cx))
                .is_err();
            if gone {
                break;
            }
        }));
        self.live_round(Trigger::Start, cx);
    }

    /// The update notification was clicked: Later no longer hides the bar (`live:reveal`).
    pub(super) fn clear_update_later(&mut self) {
        self.alerts.write().later = None;
    }

    /// A round's update check: when nothing is under way, unless Settings turned them off.
    pub(super) fn live_update_check(&mut self, cx: &mut Context<Self>) {
        let quiet = matches!(
            *self.update.read(),
            UpdateState::Idle | UpdateState::Current(_) | UpdateState::Error(_)
        );
        let off =
            wraithgrid_core::prefs::text(&self.config().settings.prefs, "updateAlerts") == "off";
        if quiet && !off && self.config().settings.check_updates_on_launch {
            self.check_updates(true, cx);
        }
    }

    /// `WRAITHGRID_FAKE_UPDATE=<version>` (debug builds): a newer release is known, for a look.
    /// `WRAITHGRID_FAKE_UPDATE_STATE=checking|downloading|verifying|installing` holds the
    /// updater there instead (About's sweep and "X MB / Y MB"), without any download.
    pub(super) fn fake_update(&mut self) {
        if !cfg!(debug_assertions) {
            return;
        }
        let Ok(version) = std::env::var("WRAITHGRID_FAKE_UPDATE") else {
            return;
        };
        let forced = std::env::var("WRAITHGRID_FAKE_UPDATE_STATE").ok();
        if forced.is_some() && !matches!(*self.update.read(), UpdateState::Idle) {
            return;
        }
        if bar_version(&self.update.read()).is_none() {
            let tag = format!("v{version}");
            let downloading = |percent: u8| UpdateState::Downloading {
                version: version.clone(),
                percent,
                done: 41_900_000 * percent as u64 / 100,
                total: Some(41_900_000),
                cancel: Default::default(),
            };
            self.update.set(match forced.as_deref() {
                Some("checking") => UpdateState::Checking,
                Some("downloading") => downloading(42),
                Some("verifying") => downloading(100),
                Some("installing") => UpdateState::Installing(version),
                _ => UpdateState::Available(update::ReleaseInfo {
                    url: update::release_page_url(&tag),
                    version,
                    tag,
                    notes: "## A faster grid\n\nPanes open sooner.".into(),
                    published_at: None,
                    assets: vec![],
                }),
            });
        }
    }

    /// `useUpdateAction`: the buttons for where the updater is, and the line that goes with
    /// them (downloading, installing, an error). With no newer release known, Download opens
    /// `fallback`'s release page (the unsupported row's minimum version).
    pub(super) fn update_action(
        &mut self,
        fallback: Option<String>,
        cx: &mut Context<Self>,
    ) -> (Option<String>, Vec<AnyElement>) {
        let p = pal(cx);
        let sm = |b: Stateful<Div>| b.tab_ring(p.acct);
        // Copies that can't update themselves offer Download (#218: macOS run from the dmg or
        // Downloads; About says why).
        let manual = crate::about_view::in_place().is_err();
        let update = self.update.read().clone();
        match &update {
            UpdateState::Downloading {
                version, percent, ..
            } => (
                Some(t!(
                    "Downloading {version}… {percent}%",
                    version = version,
                    percent = percent
                )),
                vec![sm(ui_btn("upd-cancel", BtnKind::Ghost, &p))
                    .a11y_button(t!("Cancel"))
                    .child(t!("Cancel"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cancel_update();
                        cx.notify();
                    }))
                    .into_any_element()],
            ),
            UpdateState::Installing(v) => (
                Some(t!(
                    "Installing {v}. Wraithgrid restarts when it is done.",
                    v = v
                )),
                vec![],
            ),
            UpdateState::Ready { .. } => (
                None,
                vec![sm(ui_btn("upd-restart", BtnKind::Primary, &p))
                    .a11y_button(t!("Restart to update"))
                    .child(t!("Restart to update"))
                    .on_click(cx.listener(|this, _, _, cx| this.run_update(cx)))
                    .into_any_element()],
            ),
            UpdateState::Failed { release, error } => {
                let url = release.url.clone();
                let retry = crate::about_view::can_retry(error).then(|| {
                    sm(ui_btn("upd-retry", BtnKind::Plain, &p))
                        .a11y_button(t!("Try again"))
                        .child(t!("Try again"))
                        .on_click(cx.listener(|this, _, _, cx| this.run_update(cx)))
                        .into_any_element()
                });
                (
                    Some(error.clone()),
                    retry
                        .into_iter()
                        .chain([sm(ui_btn("upd-download", BtnKind::Plain, &p))
                            .a11y_button(t!("Download"))
                            .child(t!("Download"))
                            .on_click(move |_, _, cx| cx.open_url(&url))
                            .into_any_element()])
                        .collect(),
                )
            }
            UpdateState::Available(_) => {
                // Builds that can't update themselves open the release page instead.
                let label = if manual {
                    t!("Download")
                } else {
                    t!("Update now")
                };
                let kind = if manual {
                    BtnKind::Plain
                } else {
                    BtnKind::Primary
                };
                (
                    None,
                    vec![sm(ui_btn("upd-now", kind, &p))
                        .a11y_button(label)
                        .child(label)
                        .on_click(cx.listener(|this, _, _, cx| this.run_update(cx)))
                        .into_any_element()],
                )
            }
            UpdateState::Idle
            | UpdateState::Checking
            | UpdateState::Current(_)
            | UpdateState::Error(_) => {
                let url = download_url(fallback.as_deref());
                (
                    None,
                    vec![sm(ui_btn("upd-download", BtnKind::Plain, &p))
                        .a11y_button(t!("Download"))
                        .child(t!("Download"))
                        .on_click(move |_, _, cx| cx.open_url(&url))
                        .into_any_element()],
                )
            }
        }
    }

    /// `UpdateRow`: "Wraithgrid X is ready", the action, What's new and Later; the detail is
    /// the action's line, else the release's headline. None when there is nothing to say.
    pub(super) fn update_row(
        &mut self,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if wraithgrid_core::prefs::text(&self.config().settings.prefs, "updateAlerts") == "off" {
            return None;
        }
        let version = bar_version(&self.update.read())?;
        if later_holds(
            &self.alerts.read().later,
            &version,
            wraithgrid_usage::now_ms(),
        ) {
            return None;
        }
        let p = pal(cx);
        let sm = |b: Stateful<Div>| b.tab_ring(p.acct);
        let headline = match &*self.update.read() {
            UpdateState::Available(r)
            | UpdateState::Ready { release: r, .. }
            | UpdateState::Failed { release: r, .. } => {
                wraithgrid_core::release_notes::headline(&r.notes)
            }
            _ => None,
        };
        let (line, mut buttons) = self.update_action(None, cx);
        let detail = line.or(headline).filter(|_| !narrow);
        let later = version.clone();
        buttons.push(
            sm(ui_btn("upd-whats-new", BtnKind::Ghost, &p))
                .a11y_button(t!("What’s new"))
                .child(t!("What’s new"))
                .on_click(cx.listener(|this, _, window, cx| this.show_updates(window, cx)))
                .into_any_element(),
        );
        buttons.push(
            sm(ui_btn("upd-later", BtnKind::Ghost, &p))
                .a11y_button(t!("Later"))
                .child(t!("Later"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.alerts.write().later =
                        Some((later.clone(), wraithgrid_usage::now_ms() + LATER_MS));
                    cx.notify();
                }))
                .into_any_element(),
        );
        Some(live_row(
            Row {
                id: "live-bar",
                label: t!("Update"),
                key: format!("upd-{version}"),
                warn: false,
                title: t!("Wraithgrid {version} is ready", version = version),
                detail,
            },
            buttons,
            &p,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute (through `gpui_kit::*`); these are plain tests.
    use core::prelude::v1::test;

    fn release(v: &str) -> update::ReleaseInfo {
        update::ReleaseInfo {
            version: v.into(),
            tag: format!("v{v}"),
            url: String::new(),
            notes: String::new(),
            published_at: None,
            assets: vec![],
        }
    }

    #[test]
    fn bar_follows_the_updater() {
        assert_eq!(bar_version(&UpdateState::Idle), None);
        assert_eq!(bar_version(&UpdateState::Current(1)), None);
        assert_eq!(bar_version(&UpdateState::Error("x".into())), None);
        assert_eq!(
            bar_version(&UpdateState::Available(release("2.17.0"))).as_deref(),
            Some("2.17.0")
        );
        assert_eq!(
            bar_version(&UpdateState::Installing("2.17.0".into())).as_deref(),
            Some("2.17.0")
        );
    }

    #[test]
    fn later_hides_that_version_only() {
        let later = Some(("2.17.0".to_string(), 1_000));
        assert!(later_holds(&later, "2.17.0", 999));
        assert!(
            !later_holds(&later, "2.17.0", 1_000),
            "a day later it shows again"
        );
        assert!(!later_holds(&later, "2.18.0", 10), "a newer version shows");
        assert!(!later_holds(&None, "2.17.0", 10));
    }

    #[test]
    fn download_goes_to_the_release_page() {
        assert_eq!(
            download_url(Some("2.18.0")),
            "https://github.com/cachewraith/wraithgrid/releases/tag/v2.18.0"
        );
        assert_eq!(download_url(Some("v2.18.0")), download_url(Some("2.18.0")));
        assert_eq!(download_url(None), LATEST_RELEASE_URL);
    }
}

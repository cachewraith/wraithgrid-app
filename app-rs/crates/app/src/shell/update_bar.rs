//! The update bar (2.16, `LiveBars.tsx` UpdateRow, `.live-bar` in ui.css): one plain row at the
//! top of the main area, "Wraithgrid X is ready", with Update now (or Download where the build
//! can't update itself), What's new and Later. While it downloads or installs it says so in
//! the same row. Later hides it for that version for a day (or until the next launch);
//! Settings → Updates → Update alerts `off` hides it. Text only; color marks nothing here.
//! While the window is open, a check runs every 30 minutes (2.16).

use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::update;

use super::icons::z;
use super::{sidebar::pal, ui_btn, BtnKind, Shell, UpdateState};
use crate::a11y::A11y as _;

/// Later hides the bar this long (or until the next launch).
const LATER_MS: i64 = 24 * 60 * 60 * 1000;
/// How often a new version is looked for while Wraithgrid runs.
const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub(super) struct UpdateBar {
    /// Later: this version, hidden until then (ms).
    later: Option<(String, i64)>,
    _check: Option<Task<()>>,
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

impl Shell {
    /// The 30-minute check, started once the window draws.
    fn ensure_update_checks(&mut self, cx: &mut Context<Self>) {
        if self.alerts._check.is_some() || self.blocked.is_some() {
            return;
        }
        self.alerts._check = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(CHECK_EVERY).await;
            let gone = this
                .update(cx, |this, cx| {
                    let quiet = matches!(
                        this.update,
                        UpdateState::Idle | UpdateState::Current(_) | UpdateState::Error(_)
                    );
                    let off =
                        wraithgrid_core::prefs::text(&this.config().settings.prefs, "updateAlerts")
                            == "off";
                    if quiet && !off && this.config().settings.check_updates_on_launch {
                        this.check_updates(false, cx);
                    }
                })
                .is_err();
            if gone {
                break;
            }
        }));
    }

    /// `WRAITHGRID_FAKE_UPDATE=<version>` (debug builds): a newer release is known, for a look.
    fn fake_update(&mut self) {
        if !cfg!(debug_assertions) {
            return;
        }
        let Ok(version) = std::env::var("WRAITHGRID_FAKE_UPDATE") else {
            return;
        };
        if bar_version(&self.update).is_none() {
            let tag = format!("v{version}");
            self.update = UpdateState::Available(update::ReleaseInfo {
                url: update::release_page_url(&tag),
                version,
                tag,
                notes: String::new(),
                published_at: None,
                assets: vec![],
            });
        }
    }

    /// The bar over the panes, or None when there is nothing to say.
    pub(super) fn update_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.ensure_update_checks(cx);
        self.fake_update();
        if wraithgrid_core::prefs::text(&self.config().settings.prefs, "updateAlerts") == "off" {
            return None;
        }
        let version = bar_version(&self.update)?;
        if later_holds(&self.alerts.later, &version, wraithgrid_usage::now_ms()) {
            return None;
        }
        let p = pal(cx);
        let sm = |b: Stateful<Div>| b.h(z(26.)).px(z(10.)).text_size(z(12.));
        // Copies that can't update themselves offer Download (#218: macOS run from the dmg or
        // Downloads also says to move it to Applications).
        let in_place = crate::about_view::in_place();
        let manual = in_place.is_err();
        let (line, buttons): (Option<String>, Vec<AnyElement>) = match &self.update {
            UpdateState::Downloading {
                version, percent, ..
            } => (
                Some(format!("Downloading {version}… {percent}%")),
                vec![sm(ui_btn("upd-cancel", BtnKind::Ghost, &p))
                    .a11y_button("Cancel")
                    .child("Cancel")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cancel_update();
                        cx.notify();
                    }))
                    .into_any_element()],
            ),
            UpdateState::Installing(v) => (
                Some(format!(
                    "Installing {v}. Wraithgrid restarts when it is done."
                )),
                vec![],
            ),
            UpdateState::Ready { .. } => (
                None,
                vec![sm(ui_btn("upd-restart", BtnKind::Primary, &p))
                    .a11y_button("Restart to update")
                    .child("Restart to update")
                    .on_click(cx.listener(|this, _, _, cx| this.run_update(cx)))
                    .into_any_element()],
            ),
            UpdateState::Failed { release, error } => {
                let url = release.url.clone();
                let retry = crate::about_view::can_retry(error).then(|| {
                    sm(ui_btn("upd-retry", BtnKind::Plain, &p))
                        .a11y_button("Try again")
                        .child("Try again")
                        .on_click(cx.listener(|this, _, _, cx| this.run_update(cx)))
                        .into_any_element()
                });
                (
                    Some(error.clone()),
                    retry
                        .into_iter()
                        .chain([sm(ui_btn("upd-download", BtnKind::Plain, &p))
                            .a11y_button("Download")
                            .child("Download")
                            .on_click(move |_, _, cx| cx.open_url(&url))
                            .into_any_element()])
                        .collect(),
                )
            }
            _ => {
                // Builds that can't update themselves open the release page instead.
                let label = if manual { "Download" } else { "Update now" };
                let kind = if manual {
                    BtnKind::Plain
                } else {
                    BtnKind::Primary
                };
                (
                    crate::about_view::in_place_note(in_place).map(str::to_string),
                    vec![sm(ui_btn("upd-now", kind, &p))
                        .a11y_button(label)
                        .child(label)
                        .on_click(cx.listener(|this, _, _, cx| this.run_update(cx)))
                        .into_any_element()],
                )
            }
        };
        let later = version.clone();
        Some(
            div()
                .id("live-bar")
                .role(Role::Region)
                .aria_label("Update")
                .flex_none()
                .flex()
                .items_center()
                .gap(z(8.))
                .min_h(z(38.))
                .pl(z(14.))
                .pr(z(10.))
                .py(z(4.))
                .mb(z(super::PANEL_GAP))
                .text_size(z(12.5))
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
                                .text_color(p.tx)
                                .child(format!("Wraithgrid {version} is ready")),
                        )
                        .when_some(line, |d, l| {
                            d.child(div().min_w(px(0.)).truncate().child(l))
                        }),
                )
                .children(buttons)
                .child(
                    sm(ui_btn("upd-whats-new", BtnKind::Ghost, &p))
                        .a11y_button("What’s new")
                        .child("What’s new")
                        .on_click(cx.listener(|this, _, window, cx| this.show_updates(window, cx))),
                )
                .child(
                    sm(ui_btn("upd-later", BtnKind::Ghost, &p))
                        .a11y_button("Later")
                        .child("Later")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.alerts.later =
                                Some((later.clone(), wraithgrid_usage::now_ms() + LATER_MS));
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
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
}

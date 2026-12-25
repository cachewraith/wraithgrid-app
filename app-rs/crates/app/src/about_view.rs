//! About (`AboutView.tsx`, Settings → About, #124): the Updates card with each install step
//! (Download · Verify · Ready · Restart), and What's new: the versions beside the chosen one's
//! notes, New as cards and Fixed as a list. The update itself is the window's (`Shell`'s
//! updater, the same one the title bar button drives); this view shows it and asks it.
//! Motion as 2.16: the status sweeps while it checks, downloads or installs, the version list
//! stays in view while the notes scroll, picked notes fade in; narrow, it stacks.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::component::text::{TextView, TextViewState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;
use wraithgrid_core::paths::current_user_data_dir;
use wraithgrid_core::release_notes::{
    cmp_versions, note_parts, parse_whats_new, release_page_url, NoteParts, NotesView,
};
use wraithgrid_core::update::{self, CheckResult, PackageKind, ReleaseInfo};
use wraithgrid_core::update_mac;

use crate::page::{z, Btn};
use crate::runtime::APP_VERSION;
use crate::settings::SettingsView;
use crate::shell::{Shell, UpdateState};
use crate::switch::Switch;

const WHATS_NEW: &str = include_str!("../../../../docs/WHATS-NEW.md");
/// Unauthenticated GitHub API calls are limited to 60 an hour: repeated clicks wait.
const MIN_CHECK_INTERVAL: Duration = Duration::from_secs(30);
const STEPS: [&str; 4] = ["Download", "Verify", "Ready", "Restart"];
/// `@container main (max-width: 760px)`: Settings' 220px nav and 88px of padding around
/// About, so About itself at 760 - 308 or less.
const NARROW: f32 = 760. - 220. - 88.;

fn notes_file() -> PathBuf {
    current_user_data_dir().join("release-notes.json")
}

/// Records this run in release-notes.json (the version that ran last), once at launch; the
/// version that ran before when the app was updated.
pub fn record_launch() -> Option<String> {
    wraithgrid_core::release_notes::start(&notes_file(), APP_VERSION)
}

/// After every check that reached GitHub: keeps the latest release's notes for after the
/// update; a check allowed to alert (`launch`, see `Shell::check_updates`) that found a newer
/// release returns the OS notice to show, once per version (`update-notify.ts`).
pub fn after_check(result: &CheckResult, launch: bool) -> Option<(String, String)> {
    let (CheckResult::Available { latest, .. } | CheckResult::Current { latest, .. }) = result
    else {
        return None;
    };
    wraithgrid_core::release_notes::remember(&notes_file(), latest);
    let state = current_user_data_dir().join("update-notified.json");
    (launch && matches!(result, CheckResult::Available { .. }))
        .then(|| wraithgrid_core::release_notes::notice_once(&state, APP_VERSION, latest))
        .flatten()
}

/// Whether this copy installs an update itself (`in_place` in desktop-rs/src/ipc/update.rs):
/// Ok(its package kind), or Err(why not), and the release page is the way. Shared by the
/// update bar, About and `Shell::run_update`.
pub(crate) fn in_place() -> Result<PackageKind, &'static str> {
    let exe = std::env::current_exe().unwrap_or_default();
    in_place_for(update::package_kind(&exe, |k| std::env::var(k).ok()), &exe)
}

/// `in_place` for this kind and executable: a build from source can't; on macOS (#218) only an
/// installed `Wraithgrid.app` can, not one run from the dmg or Downloads (App Translocation).
pub(crate) fn in_place_for(kind: PackageKind, exe: &Path) -> Result<PackageKind, &'static str> {
    match kind {
        PackageKind::Manual => Err(update::MANUAL),
        PackageKind::Mac => match update_mac::bundle_of(exe) {
            None => Err(update::MANUAL),
            Some(b) if update_mac::is_translocated(&b) => Err(update_mac::MOVE_TO_APPLICATIONS),
            Some(_) => Ok(kind),
        },
        _ => Ok(kind),
    }
}

/// The note beside Download for a copy that could update once moved (macOS: to Applications);
/// None for one that never can (a build from source) or one that can.
pub(crate) fn in_place_note(in_place: Result<PackageKind, &'static str>) -> Option<&'static str> {
    in_place.err().filter(|why| *why != update::MANUAL)
}

/// macOS (#218): replaces this `Wraithgrid.app` with the one in the downloaded zip
/// (`update_mac::install`: signature checked, the old app back on any failure, the admin
/// password asked once for a folder we can't write to). Ok(the command that opens the new app
/// once this process has quit); never `current_exe()`, a path inside the replaced bundle.
pub(crate) fn install_mac(zip: &Path) -> Result<(String, Vec<String>), String> {
    let exe = std::env::current_exe().unwrap_or_default();
    let bundle = update_mac::bundle_of(&exe).ok_or_else(|| update::MANUAL.to_string())?;
    update_mac::install(zip, &bundle, &update_mac::run).map_err(|e| {
        eprintln!("[wraithgrid] update: {e}");
        mac_install_error(&e).to_string()
    })?;
    Ok(update_mac::relaunch_command(std::process::id(), &bundle))
}

/// What a failed macOS install says (desktop-rs `restart`): its own message, which may carry
/// details after it, else the generic one.
pub(crate) fn mac_install_error(error: &str) -> &'static str {
    [
        update_mac::MOVE_TO_APPLICATIONS,
        update_mac::ADMIN_REFUSED,
        update_mac::SWAP_FAILED,
        update::MANUAL,
    ]
    .into_iter()
    .find(|m| error.starts_with(m))
    .unwrap_or("The update was cancelled or could not be installed.")
}

/// A failed update worth trying again: not one that says to download it by hand.
pub(crate) fn can_retry(error: &str) -> bool {
    ![
        update::MANUAL,
        update_mac::MOVE_TO_APPLICATIONS,
        update_mac::ADMIN_REFUSED,
        update_mac::SWAP_FAILED,
    ]
    .contains(&error)
}

/// Gives Settings its About tab, reading and driving `shell`'s updater.
pub fn attach(
    settings: &Entity<SettingsView>,
    shell: WeakEntity<Shell>,
    on_launch: bool,
    cx: &mut App,
) {
    let about = cx.new(|cx| AboutView::new(shell, on_launch, cx));
    settings.update(cx, |s, cx| s.set_about(about, cx));
}

pub enum AboutEvent {
    /// Settings → check for updates when Wraithgrid starts.
    CheckOnLaunch(bool),
}

pub struct AboutView {
    shell: WeakEntity<Shell>,
    /// Whether this copy updates itself (`in_place`).
    in_place: Result<PackageKind, &'static str>,
    on_launch: bool,
    notes: NotesView,
    bundled_parts: HashMap<String, NoteParts>,
    /// The newest release a check found, kept while it downloads.
    latest: Option<ReleaseInfo>,
    picked: Option<String>,
    later: bool,
    last_check: Option<Instant>,
    markdown: HashMap<String, Entity<TextViewState>>,
    /// About's width last frame, for its narrow layout.
    width: crate::page::PageWidth,
    _observe: Option<Subscription>,
}

struct Entry {
    version: String,
    title: String,
    date: Option<String>,
    notes: String,
    tag: Option<&'static str>,
}

impl AboutView {
    fn new(shell: WeakEntity<Shell>, on_launch: bool, cx: &mut Context<Self>) -> Self {
        let bundled = parse_whats_new(WHATS_NEW);
        let notes = wraithgrid_core::release_notes::view(&notes_file(), APP_VERSION, &bundled);
        let observe = shell
            .upgrade()
            .map(|s| cx.observe(&s, |_, _, cx| cx.notify()));
        AboutView {
            shell,
            in_place: in_place(),
            on_launch,
            notes,
            bundled_parts: HashMap::new(),
            latest: None,
            picked: None,
            later: false,
            last_check: None,
            markdown: HashMap::new(),
            width: crate::page::PageWidth::default(),
            _observe: observe,
        }
    }

    /// About is narrow (`@container main (max-width: 760px)`).
    fn narrow(&self) -> bool {
        self.width.get() <= NARROW
    }

    fn state(&self, cx: &App) -> UpdateState {
        self.shell
            .upgrade()
            .map_or(UpdateState::Idle, |s| s.read(cx).update_state().clone())
    }

    fn with_shell(&self, cx: &mut App, f: impl FnOnce(&mut Shell, &mut Context<Shell>)) {
        if let Some(shell) = self.shell.upgrade() {
            shell.update(cx, f);
        }
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        if self
            .last_check
            .is_some_and(|t| t.elapsed() < MIN_CHECK_INTERVAL)
        {
            return;
        }
        self.last_check = Some(Instant::now());
        self.with_shell(cx, |s, cx| s.check_updates(false, cx));
    }

    fn open_page(&self, version: &str, cx: &mut App) {
        let url = self
            .latest
            .as_ref()
            .filter(|r| r.version == version)
            .map_or_else(|| release_page_url(version), |r| r.url.clone());
        cx.open_url(&url);
    }

    fn parts(&mut self, notes: &str) -> NoteParts {
        self.bundled_parts
            .entry(notes.to_string())
            .or_insert_with(|| note_parts(notes))
            .clone()
    }

    fn md(&mut self, text: &str, cx: &mut Context<Self>) -> TextView {
        let state = self
            .markdown
            .entry(text.to_string())
            .or_insert_with(|| cx.new(|cx| TextViewState::markdown(text, cx)))
            .clone();
        TextView::new(&state).selectable(true)
    }

    /// One clear state at a time: up to date · available (its headlines) · downloading ·
    /// verifying · ready to restart · restarting · failed.
    fn updates_card(&mut self, state: &UpdateState, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let manual = self.in_place.is_err();
        let mac = self.in_place == Ok(PackageKind::Mac);
        let mut note: Option<&'static str> = None;
        let mut buttons: Vec<AnyElement> = Vec::new();
        let mut steps: Option<Div> = None;
        let mut failed = false;
        let mut headlines: Option<(String, Vec<String>)> = None;
        let narrow = self.narrow();
        let acct = crate::theme::accent(cx);
        let ok = |t: String| status_line("Check", theme.success, t);
        let warn = |t: String| status_line("Warn", theme.warning, t);
        let target: Option<String>;
        let status: Div = match state {
            UpdateState::Downloading {
                version,
                percent,
                done,
                total,
                ..
            } => {
                target = Some(version.clone());
                // The file is checked against SHA256SUMS once it's all here: the Verify step.
                let verifying = *percent >= 100;
                buttons.push(
                    btn("upd-cancel", "Cancel", None, Btn::Ghost, cx)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.with_shell(cx, |s, _| s.cancel_update())
                        }))
                        .into_any_element(),
                );
                let pct = *percent;
                let size = download_detail(pct, *done, *total);
                // `role=progressbar` around the steps, 0–100.
                steps = Some(
                    div().child(
                        div()
                            .id("ab-progress")
                            .role(Role::ProgressIndicator)
                            .aria_label(format!("Downloading {version}"))
                            .aria_min_numeric_value(0.)
                            .aria_max_numeric_value(100.)
                            .aria_numeric_value(pct as f64)
                            .child(steps_row(
                                if verifying { 1 } else { 0 },
                                false,
                                pct,
                                |i| match i {
                                    0 => size.clone(),
                                    1 if verifying => "checking…".into(),
                                    _ => String::new(),
                                },
                                narrow,
                                cx,
                            )),
                    ),
                );
                sweeping(
                    if verifying {
                        "Checking the download".to_string()
                    } else {
                        format!("Downloading {version}")
                    },
                    cx,
                )
            }
            UpdateState::Ready { release, .. } => {
                target = Some(release.version.clone());
                // `.ab-in`: Later and Restart now rise in once it's ready (350ms).
                if !self.later {
                    buttons.push(ab_in(
                        btn("upd-later", "Later", None, Btn::Ghost, cx).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.later = true;
                                cx.notify();
                            },
                        )),
                        "ab-in-later",
                    ));
                }
                buttons.push(ab_in(
                    btn(
                        "upd-restart",
                        "Restart now",
                        Some("Restart"),
                        Btn::Primary,
                        cx,
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.with_shell(cx, |s, cx| s.run_update(cx))),
                    ),
                    "ab-in-restart",
                ));
                steps = Some(steps_row(2, true, 100, checked, narrow, cx));
                ok(if self.later {
                    format!(
                        "{} is downloaded. Restart when you are ready.",
                        release.version
                    )
                } else {
                    format!(
                        "{} is downloaded. Restart Wraithgrid to finish; running panes close.",
                        release.version
                    )
                })
            }
            UpdateState::Installing(version) => {
                target = Some(version.clone());
                steps = Some(steps_row(3, false, 100, checked, narrow, cx));
                sweeping(
                    format!("Installing {version}. Wraithgrid restarts when it is done."),
                    cx,
                )
            }
            UpdateState::Failed { release, error } => {
                target = Some(release.version.clone());
                failed = true;
                if can_retry(error) {
                    buttons.push(
                        btn("upd-retry", "Retry", Some("Restart"), Btn::Plain, cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.with_shell(cx, |s, cx| s.run_update(cx))
                            }))
                            .into_any_element(),
                    );
                }
                let v = release.version.clone();
                buttons.push(
                    btn(
                        "upd-page",
                        "Open release page",
                        Some("Import"),
                        Btn::Primary,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.open_page(&v, cx)))
                    .into_any_element(),
                );
                warn(error.clone())
            }
            UpdateState::Checking => {
                target = None;
                sweeping("Checking GitHub for a newer release…".into(), cx)
            }
            UpdateState::Idle => {
                target = None;
                plain("Not checked yet.".into())
            }
            UpdateState::Error(e) => {
                target = None;
                warn(e.clone())
            }
            UpdateState::Current(at) => {
                target = None;
                let ago = ago(*at, wraithgrid_usage::now_ms());
                ok(format!(
                    "Up to date · checked {}",
                    if ago == "now" {
                        "just now".into()
                    } else {
                        format!("{ago} ago")
                    }
                ))
            }
            UpdateState::Available(r) => {
                target = Some(r.version.clone());
                let v = r.version.clone();
                buttons.push(if manual {
                    btn(
                        "upd-page",
                        "Open release page",
                        Some("Import"),
                        Btn::Primary,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.open_page(&v, cx)))
                    .into_any_element()
                } else {
                    btn(
                        "upd-download",
                        &format!("Download {}", r.version),
                        Some("Import"),
                        Btn::Primary,
                        cx,
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.with_shell(cx, |s, cx| s.run_update(cx))),
                    )
                    .into_any_element()
                });
                // Run from the dmg or Downloads: move it to Applications first (#218).
                note = in_place_note(self.in_place);
                let added = self.parts(&r.notes).added;
                if !added.is_empty() {
                    headlines = Some((
                        r.version.clone(),
                        added.into_iter().take(4).map(|i| i.name).collect(),
                    ));
                }
                let date = r.published_at.as_deref().and_then(format_date);
                status_line(
                    "ArrowUp",
                    acct,
                    format!(
                        "{} is out{}",
                        r.version,
                        date.map(|d| format!(" · {d}")).unwrap_or_default()
                    ),
                )
            }
        };
        let busy = matches!(
            state,
            UpdateState::Downloading { .. }
                | UpdateState::Ready { .. }
                | UpdateState::Installing(_)
        );
        if !busy && !failed {
            let checking = matches!(state, UpdateState::Checking);
            buttons.push(
                btn(
                    "upd-check",
                    if checking {
                        "Checking…"
                    } else {
                        "Check for updates"
                    },
                    Some("Restart"),
                    Btn::Plain,
                    cx,
                )
                .when(checking, |d| d.opacity(0.5))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !checking {
                        this.check(cx);
                    }
                }))
                .into_any_element(),
            );
        }
        let on = self.on_launch;
        let fa = theme.muted_foreground.opacity(0.72);
        div()
            .id("updates")
            .role(Role::Group)
            .aria_label("Updates")
            .relative()
            .child(self.width.measure_at(&[NARROW]))
            // `.ab-upd`: 24 26 18, radius 12, the text colour at 4%, no border.
            .pt(z(24.))
            .px(z(26.))
            .pb(z(18.))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(theme.foreground.opacity(0.04))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(z(18.))
                    // `[data-state='installing'] .ab-top`: faded while it installs.
                    .when(matches!(state, UpdateState::Installing(_)), |d| {
                        d.opacity(0.45)
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(div().text_size(z(13.)).text_color(fa).child("Wraithgrid"))
                            .child(
                                div()
                                    .mt(z(2.))
                                    .flex()
                                    .items_baseline()
                                    .whitespace_nowrap()
                                    .text_size(z(34.))
                                    .line_height(relative(1.15))
                                    .child(APP_VERSION)
                                    .when_some(target.filter(|t| t != APP_VERSION), |d, t| {
                                        d.child(div().text_color(fa).child("\u{a0}→\u{a0}"))
                                            .child(t)
                                    }),
                            )
                            .child(
                                // `.ab-state`: `role=status` (GPUI has no `aria-live`).
                                status
                                    .id("ab-state")
                                    .role(Role::Status)
                                    .min_h(z(24.))
                                    .mt(z(8.))
                                    .text_size(z(14.))
                                    .text_color(theme.muted_foreground),
                            )
                            .when_some(note, |d, n| {
                                d.child(div().mt(z(4.)).text_size(z(13.)).text_color(fa).child(n))
                            }),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .gap(z(8.))
                            .children(buttons),
                    ),
            )
            .children(steps.map(|s| s.mt(z(22.))))
            .when_some(headlines, |d, (version, items)| {
                // `.ab-in-ver`: under a rule, 18px down.
                d.child(
                    div()
                        .mt(z(18.))
                        .pt(z(16.))
                        .border_t_1()
                        .border_color(theme.foreground.opacity(0.08))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(z(13.))
                                .text_color(fa)
                                .child(format!("In {version}")),
                        )
                        // `.ab-in-ver ul`: two columns (narrow, one), 14px 500, no bullets.
                        .child(
                            div()
                                .mt(z(8.))
                                .grid()
                                .grid_cols(if narrow { 1 } else { 2 })
                                .gap_x(z(24.))
                                .gap_y(z(6.))
                                .text_size(z(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .children(items.into_iter().map(|h| div().child(h))),
                        ),
                )
            })
            // `.ab-ft`: 18px down, under a rule; 13.5px in `--mu`; the accent switch.
            .child(
                div()
                    .mt(z(18.))
                    .pt(z(14.))
                    .border_t_1()
                    .border_color(theme.foreground.opacity(0.08))
                    .flex()
                    .items_center()
                    .gap(z(12.))
                    .text_size(z(13.))
                    .text_color(theme.muted_foreground)
                    .child(
                        Switch::new("upd-launch")
                            .color(acct)
                            .checked(on)
                            .accessibility_label("Check when Wraithgrid starts")
                            .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                this.on_launch = *v;
                                cx.emit(AboutEvent::CheckOnLaunch(*v));
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1().child("Check when Wraithgrid starts"))
                    .child(
                        div()
                            .ml_auto()
                            .whitespace_nowrap()
                            .text_size(z(12.))
                            .text_color(fa)
                            .child(if manual {
                                "GitHub releases"
                            } else if mac {
                                "GitHub releases · asks for your password if Applications needs it"
                            } else {
                                "GitHub releases · on Linux your password is asked for"
                            }),
                    ),
            )
            .into_any_element()
    }

    /// Every known version, newest first: the release a check found, the installed one
    /// (listed even without notes, so it can say so), and the saved/bundled earlier ones.
    fn entries(&mut self) -> Vec<Entry> {
        let mut out: Vec<Entry> = Vec::new();
        if let Some(r) = self.latest.clone() {
            let title = self.parts(&r.notes).title.unwrap_or_default();
            out.push(Entry {
                version: r.version.clone(),
                title,
                date: r.published_at.clone(),
                notes: r.notes.clone(),
                tag: Some("new"),
            });
        }
        let saved = self.notes.installed.iter().chain(&self.notes.earlier);
        for n in saved {
            if !out.iter().any(|e| e.version == n.version) {
                out.push(Entry {
                    version: n.version.clone(),
                    title: n.title.clone(),
                    date: n.date.clone(),
                    notes: n.notes.clone(),
                    tag: (n.version == APP_VERSION).then_some("installed"),
                });
            }
        }
        if !out.iter().any(|e| e.version == APP_VERSION) {
            out.push(Entry {
                version: APP_VERSION.into(),
                title: String::new(),
                date: None,
                notes: String::new(),
                tag: Some("installed"),
            });
        }
        out.sort_by(|a, b| cmp_versions(&b.version, &a.version));
        out
    }

    fn whats_new(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let entries = self.entries();
        let narrow = self.narrow();
        let acct = crate::theme::accent(cx);
        let fa = theme.muted_foreground.opacity(0.72);
        let (fill, fill2) = (
            theme.foreground.opacity(0.06),
            theme.foreground.opacity(0.105),
        );
        let sel = entries
            .iter()
            .position(|e| Some(&e.version) == self.picked.as_ref())
            .or_else(|| entries.iter().position(|e| e.tag == Some("new")))
            .or_else(|| entries.iter().position(|e| e.version == APP_VERSION))
            .unwrap_or(0);
        let list = entries.iter().enumerate().map(|(i, e)| {
            let parts = self.parts(&e.notes);
            let title = cap(if e.title.is_empty() {
                parts.title.as_deref().unwrap_or("Release notes")
            } else {
                &e.title
            });
            let version = e.version.clone();
            let tip = title.clone();
            // `.ab-vr`: 8 12, radius 8; `--hover` under the pointer, `--sel` when chosen.
            div()
                .id(SharedString::from(format!("ver-{}", e.version)))
                .a11y_toggle(format!("Version {}", e.version), i == sel)
                .px(z(12.))
                .py(z(8.))
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .when(i == sel, |d| d.bg(fill2))
                .when(i != sel, |d| {
                    d.child(crate::motion::glow(None, fill, crate::tokens::r2()))
                })
                .flex()
                .flex_col()
                .gap(z(1.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(z(8.))
                        .text_size(z(13.))
                        .child(e.version.clone())
                        // `.ab-tag`: words only, 11px; installed `--ok`, new the accent.
                        .when_some(e.tag, |d, tag| {
                            d.child(
                                div()
                                    .text_size(z(12.))
                                    .text_color(match tag {
                                        "new" => acct,
                                        "installed" => theme.success,
                                        _ => fa,
                                    })
                                    .child(tag),
                            )
                        }),
                )
                // Narrow, the versions go in a row without their titles.
                .when(!narrow, |d| {
                    d.child(
                        div()
                            .text_size(z(13.))
                            .truncate()
                            .text_color(fa)
                            .child(title),
                    )
                })
                .when(!tip.is_empty() && !narrow, |d| {
                    d.tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.picked = Some(version.clone());
                    cx.notify();
                }))
        });
        let list: Vec<_> = list.collect();
        let sel_version = entries[sel].version.clone();
        let sel_parts = self.parts(&entries[sel].notes);
        let empty =
            sel_parts.intro.is_empty() && sel_parts.added.is_empty() && sel_parts.fixed.is_empty();
        let notes = if empty {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(z(26.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(sel_version.clone()),
                )
                .child(
                    div()
                        .mt(z(6.))
                        .text_size(z(16.))
                        .text_color(theme.muted_foreground)
                        .child("No notes for this version."),
                )
                .into_any_element()
        } else {
            self.version_notes(&entries[sel], &sel_parts, false, cx)
        };
        // A patch release (x.y.1) says "everything from x.y.0": show that one below it.
        let mut nums = sel_version.split('.');
        let (maj, min, pat) = (nums.next(), nums.next(), nums.next());
        let base = match (maj, min, pat) {
            (Some(maj), Some(min), Some(pat)) if pat != "0" => {
                let want = format!("{maj}.{min}.0");
                entries.iter().find(|e| e.version == want)
            }
            _ => None,
        };
        let base = base.map(|b| {
            let parts = self.parts(&b.notes);
            self.version_notes(b, &parts, true, cx)
        });
        let page_version = sel_version.clone();
        let tx = theme.foreground;
        // `.ab-vl`: the versions and the GitHub link; narrow, in a wrapping row.
        let versions = div()
            .flex()
            .when(narrow, |d| d.flex_row().flex_wrap())
            .when(!narrow, |d| d.flex_col())
            .gap(z(2.))
            .children(list)
            .child(
                div()
                    .id("ab-all")
                    .a11y_button("Release notes on GitHub")
                    .mt(z(10.))
                    .px(z(12.))
                    .py(z(8.))
                    .flex()
                    .items_center()
                    .gap(z(6.))
                    .cursor_pointer()
                    .text_size(z(13.))
                    .text_color(fa)
                    .hover(|d| d.text_color(tx))
                    .children(crate::icons::named("Export", z(14.), fa))
                    .child("Release notes on GitHub")
                    .on_click(cx.listener(move |this, _, _, cx| this.open_page(&page_version, cx))),
            );
        // `.ab-notes`: the picked version's notes fade in (`ab-in` 250ms).
        let notes = crate::motion::rise(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(notes)
                // `.ab-base`: 30px down, under a rule, 22px in.
                .children(base.map(|b| {
                    div()
                        .mt(z(30.))
                        .pt(z(22.))
                        .border_t_1()
                        .border_color(theme.foreground.opacity(0.08))
                        .child(b)
                })),
            SharedString::from(format!("ab-notes-{sel_version}")),
            250,
            4.,
            crate::motion::ui_ease(),
        );
        // `.ab-wn`: a 22px heading 18px above the split: 210px versions that stay in view
        // (`position: sticky; top: 56px`), 36 apart; narrow, stacked 20 apart.
        div()
            .relative()
            .flex()
            .flex_col()
            .child(self.width.measure_at(&[NARROW]))
            .child(
                div()
                    .mb(z(18.))
                    .text_size(z(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("What’s new"),
            )
            .child(
                div()
                    .flex()
                    .when(narrow, |d| d.flex_col().gap(z(20.)))
                    .when(!narrow, |d| d.gap(z(36.)))
                    .map(|d| {
                        if narrow {
                            d.child(versions)
                        } else {
                            d.child(
                                crate::sticky::sticky(z(56.), versions)
                                    .w(z(210.))
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col(),
                            )
                        }
                    })
                    .child(notes),
            )
            .into_any_element()
    }

    /// One version's notes: intro, New as cards, Fixed as a list.
    fn version_notes(
        &mut self,
        e: &Entry,
        parts: &NoteParts,
        small: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let narrow = self.narrow();
        let acct = crate::theme::accent(cx);
        let fa = theme.muted_foreground.opacity(0.72);
        let title = cap(if e.title.is_empty() {
            parts.title.as_deref().unwrap_or("")
        } else {
            &e.title
        });
        let date = e.date.as_deref().and_then(format_date);
        let intro = (!parts.intro.is_empty()).then(|| self.md(&parts.intro, cx));
        let cards: Vec<Div> = parts
            .added
            // `.ab-cards`: two columns, one when narrow.
            .chunks(if narrow { 1 } else { 2 })
            .map(|pair| {
                let cells: Vec<Div> = pair
                    .iter()
                    .map(|it| {
                        // `.ab-card`: 16 20 18, radius 12, `--fill`, no border.
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .pt(z(16.))
                            .px(z(20.))
                            .pb(z(18.))
                            .rounded(crate::tokens::r3())
                            .bg(theme.foreground.opacity(0.06))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .mb(z(6.))
                                    .text_size(z(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(it.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(z(14.))
                                    .line_height(relative(1.6))
                                    .text_color(theme.muted_foreground)
                                    .child(self.md(&it.text, cx)),
                            )
                    })
                    .collect();
                // A lone card in a two-column row keeps its column's width.
                let lone = cells.len() == 1 && !narrow;
                div()
                    .flex()
                    .gap(z(12.))
                    .children(cells)
                    .when(lone, |d| d.child(div().flex_1()))
            })
            .collect();
        let n_fixed = parts.fixed.len();
        let line = theme.foreground.opacity(0.08);
        // `.ab-fixes li`: the name and its words on one wrapping line, 11px apart, rules
        // between.
        let fixes: Vec<Div> = parts
            .fixed
            .iter()
            .enumerate()
            .map(|(i, it)| {
                div()
                    .py(z(11.))
                    .when(i + 1 < n_fixed, |d| d.border_b_1().border_color(line))
                    .flex()
                    .flex_wrap()
                    .gap_x(z(8.))
                    .text_size(z(14.))
                    .line_height(relative(1.6))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .child(it.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(z(240.))
                            .text_color(theme.muted_foreground)
                            .child(self.md(&it.text, cx)),
                    )
            })
            .collect();
        // `.ab-grp`: 11.5px caps, 0.06em, 26px above and 10 below.
        let group = |label: &'static str, color: Hsla| {
            div()
                .mt(z(26.))
                .mb(z(10.))
                .text_size(z(12.))
                .text_color(color)
                .child(label)
        };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(z(14.))
                    .child(
                        div()
                            .text_size(z(if small { 18. } else { 26. }))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if small && !title.is_empty() {
                                format!("{} · {title}", e.version)
                            } else {
                                e.version.clone()
                            }),
                    )
                    // `.ab-m`: the date at the right edge, 12px `--fa`.
                    .when_some(date, |d, date| {
                        d.child(
                            div()
                                .ml_auto()
                                .whitespace_nowrap()
                                .text_size(z(12.))
                                .text_color(fa)
                                .child(date),
                        )
                    }),
            )
            .when(!small && !title.is_empty(), |d| {
                d.child(
                    div()
                        .mt(z(6.))
                        .text_size(z(16.))
                        .text_color(theme.muted_foreground)
                        .child(title.clone()),
                )
            })
            .when_some(intro, |d, intro| {
                d.child(
                    div()
                        .mt(z(14.))
                        .text_size(z(14.))
                        .line_height(relative(1.65))
                        .text_color(theme.muted_foreground)
                        .child(intro),
                )
            })
            .when(!cards.is_empty(), |d| {
                d.child(group("NEW", acct))
                    .child(div().flex().flex_col().gap(z(12.)).children(cards))
            })
            .when(!fixes.is_empty(), |d| {
                d.child(group("FIXED", theme.success))
                    .child(div().flex().flex_col().children(fixes))
            })
            .into_any_element()
    }
}

impl EventEmitter<AboutEvent> for AboutView {}

impl AboutView {
    /// The state the updates card draws, keeping the release it found.
    fn sync_state(&mut self, cx: &App) -> UpdateState {
        let state = self.state(cx);
        if let UpdateState::Available(r)
        | UpdateState::Ready { release: r, .. }
        | UpdateState::Failed { release: r, .. } = &state
        {
            self.latest = Some(r.clone());
        }
        if !matches!(state, UpdateState::Ready { .. }) {
            self.later = false;
        }
        state
    }

    /// Settings → Updates and about, first row: the updates card alone.
    pub(crate) fn updates_element(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let state = self.sync_state(cx);
        self.updates_card(&state, cx)
    }

    /// Settings → Updates and about, last row: What's new alone.
    pub(crate) fn whats_new_element(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.whats_new(cx)
    }
}

impl Render for AboutView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.sync_state(cx);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(z(44.))
            .child(self.updates_card(&state, cx))
            .child(self.whats_new(cx))
    }
}

// ---- Pieces --------------------------------------------------------------------------------

fn plain(text: String) -> Div {
    div().child(text)
}

/// `.ab-sweep`: the status while something is under way, with the light passing over it.
fn sweeping(text: String, cx: &App) -> Div {
    let theme = cx.theme();
    let id = SharedString::from(format!("ab-sweep-{text}"));
    div().child(crate::motion::shimmer(
        div(),
        id,
        text,
        theme.muted_foreground.opacity(0.72),
        theme.foreground,
    ))
}

/// `.ab-in`: rises 4px into place as it fades in (350ms, `--ui-ease`).
fn ab_in(el: Stateful<Div>, id: &'static str) -> AnyElement {
    crate::motion::rise(el, id, 350, 4., crate::motion::ui_ease())
}

/// "41.9 MB" (`fmtMB`): one decimal under 10 MB; None when the size isn't known.
fn fmt_mb(bytes: u64) -> Option<String> {
    (bytes > 0).then(|| {
        let mb = bytes as f64 / 1_000_000.;
        if bytes < 10_000_000 {
            format!("{mb:.1} MB")
        } else {
            format!("{mb:.0} MB")
        }
    })
}

/// The Download step's detail: "18 MB / 42 MB" with a known size, else the percent.
fn download_detail(percent: u8, done: u64, total: Option<u64>) -> String {
    match total.and_then(fmt_mb) {
        Some(size) => format!("{} / {size}", fmt_mb(done).unwrap_or_else(|| "0 MB".into())),
        None => format!("{percent}%"),
    }
}

/// `.ab-state` with its small icon (`IconCheck` in `--ok`, `IconWarn` in `--warn`,
/// `IconArrowUp` in the accent).
fn status_line(icon: &'static str, color: Hsla, text: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap(z(8.))
        .children(crate::icons::named(icon, z(14.), color))
        .child(text)
}

fn checked(i: usize) -> String {
    if i == 1 {
        "checked".into()
    } else {
        String::new()
    }
}

/// `.btn` / `.btn.pri` / `.btn.gh`, with its icon.
fn btn(id: &'static str, label: &str, icon: Option<&str>, kind: Btn, cx: &App) -> Stateful<Div> {
    crate::page::btn(id, label.to_string(), icon, kind, false, true, cx)
}

/// The four install steps: `at` is the one in progress, earlier ones are done.
fn steps_row(
    at: usize,
    ready: bool,
    percent: u8,
    detail: impl Fn(usize) -> String,
    narrow: bool,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    // `.ab-steps`: four columns, two when narrow.
    div()
        .grid()
        .grid_cols(if narrow { 2 } else { 4 })
        .gap(z(12.))
        .children(STEPS.iter().enumerate().map(|(i, name)| {
            let done = i < at || (ready && i == at);
            let on = i == at && !done;
            let width = if done {
                1.0
            } else if on {
                if i == 0 {
                    percent as f32 / 100.0
                } else {
                    1.0
                }
            } else {
                0.0
            };
            // `.ab-step`: the name (13.5px; dim `--fa` at 55% until reached, a check in
            // `--ok` once done), a 3px line (`--tx`, `--ok` once done) and a mono detail.
            let fa = theme.muted_foreground.opacity(0.72);
            div()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap(z(8.))
                .child(
                    div()
                        .h(z(20.))
                        .flex()
                        .items_center()
                        .gap(z(6.))
                        .text_size(z(13.))
                        .text_color(if done || on {
                            theme.foreground
                        } else {
                            fa.opacity(0.55)
                        })
                        .when(done, |d| {
                            d.children(crate::icons::named("Check", z(14.), theme.success))
                        })
                        // The step under way sweeps (`.ab-sweep` on its name).
                        .when(on, |d| {
                            d.child(crate::motion::shimmer(
                                div(),
                                SharedString::from(format!("ab-step-{name}")),
                                *name,
                                fa,
                                theme.foreground,
                            ))
                        })
                        .when(!on, |d| d.child(name.to_string())),
                )
                .child(
                    div()
                        .h(z(3.))
                        .w_full()
                        .rounded(z(2.))
                        .bg(theme.foreground.opacity(0.08))
                        .child(
                            div()
                                .h_full()
                                .rounded(z(2.))
                                .w(relative(width))
                                .bg(if done {
                                    theme.success
                                } else {
                                    theme.foreground
                                }),
                        ),
                )
                .child(
                    div()
                        .min_h(z(16.))
                        .text_size(z(12.))
                        .text_color(fa)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(detail(i)),
                )
        }))
}

/// "web preview, …" → "Web preview, …": headings in WHATS-NEW.md start lower case.
fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// `5m`, `3h`, `2d`, `4w` (`lib/time.ts` `ago`).
fn ago(then: i64, now: i64) -> String {
    let s = ((now - then) / 1000).max(0);
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        86_400..=604_799 => format!("{}d", s / 86_400),
        _ => format!("{}w", s / 604_800),
    }
}

/// "Nov 5, 2026" from `2026-11-05` or an ISO time.
fn format_date(iso: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut p = iso.get(..10)?.split('-');
    let (y, m, d) = (
        p.next()?,
        p.next()?.parse::<usize>().ok()?,
        p.next()?.parse::<u8>().ok()?,
    );
    Some(format!("{} {d}, {y}", MONTHS.get(m.checked_sub(1)?)?))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use wraithgrid_core::update::{PackageKind, MANUAL};
    use wraithgrid_core::update_mac::{ADMIN_REFUSED, MOVE_TO_APPLICATIONS, SWAP_FAILED};

    use super::{can_retry, in_place_for, in_place_note, mac_install_error};

    #[test]
    fn which_copies_update_in_place() {
        let installed = Path::new("/Applications/Wraithgrid.app/Contents/MacOS/Wraithgrid");
        let from_dmg = Path::new(
            "/private/var/folders/x/AppTranslocation/1234/d/Wraithgrid.app/Contents/MacOS/Wraithgrid",
        );
        let from_source = Path::new("/home/me/wraithgrid/app-rs/target/release/wraithgrid");
        assert_eq!(
            in_place_for(PackageKind::Mac, installed),
            Ok(PackageKind::Mac)
        );
        assert_eq!(
            in_place_for(PackageKind::Mac, from_dmg),
            Err(MOVE_TO_APPLICATIONS)
        );
        // Mac without a bundle around it can't swap anything.
        assert_eq!(in_place_for(PackageKind::Mac, from_source), Err(MANUAL));
        assert_eq!(in_place_for(PackageKind::Manual, from_source), Err(MANUAL));
        assert_eq!(
            in_place_for(PackageKind::Deb, from_source),
            Ok(PackageKind::Deb)
        );
        assert_eq!(
            in_place_for(PackageKind::Nsis, from_source),
            Ok(PackageKind::Nsis)
        );
        // Only the copy that could update once moved gets the note.
        assert_eq!(
            in_place_note(in_place_for(PackageKind::Mac, from_dmg)),
            Some(MOVE_TO_APPLICATIONS)
        );
        assert_eq!(in_place_note(Err(MANUAL)), None);
        assert_eq!(in_place_note(Ok(PackageKind::Mac)), None);
    }

    #[test]
    fn mac_install_errors_say_what_to_do() {
        assert_eq!(mac_install_error(ADMIN_REFUSED), ADMIN_REFUSED);
        assert_eq!(
            mac_install_error(&format!("{SWAP_FAILED} (ditto: exit 1)")),
            SWAP_FAILED
        );
        assert_eq!(
            mac_install_error(MOVE_TO_APPLICATIONS),
            MOVE_TO_APPLICATIONS
        );
        assert_eq!(
            mac_install_error("codesign: invalid signature"),
            "The update was cancelled or could not be installed."
        );
        assert!(!can_retry(ADMIN_REFUSED));
        assert!(!can_retry(SWAP_FAILED));
        assert!(!can_retry(MOVE_TO_APPLICATIONS));
        assert!(!can_retry(MANUAL));
        assert!(can_retry(
            "The update was cancelled or could not be installed."
        ));
    }

    #[test]
    fn the_download_step_says_megabytes_when_the_size_is_known() {
        use super::{download_detail, fmt_mb};
        assert_eq!(fmt_mb(0), None);
        assert_eq!(fmt_mb(8_430_000).as_deref(), Some("8.4 MB"));
        assert_eq!(fmt_mb(41_900_000).as_deref(), Some("42 MB"));
        assert_eq!(
            download_detail(42, 17_598_000, Some(41_900_000)),
            "18 MB / 42 MB"
        );
        assert_eq!(
            download_detail(10, 920_000, Some(9_500_000)),
            "0.9 MB / 9.5 MB"
        );
        // Nothing yet: "0 MB", as 2.16 says.
        assert_eq!(download_detail(0, 0, Some(9_500_000)), "0 MB / 9.5 MB");
        // No size from the server: the percent.
        assert_eq!(download_detail(0, 1_000_000, None), "0%");
        assert_eq!(download_detail(37, 1_000_000, Some(0)), "37%");
    }

    #[test]
    fn narrow_as_2_16s_main_at_760() {
        // About's own width, with Settings' nav and padding around it.
        assert_eq!(super::NARROW, 452.);
    }

    #[test]
    fn dates_and_ago() {
        assert_eq!(
            super::format_date("2026-11-05").as_deref(),
            Some("Nov 5, 2026")
        );
        assert_eq!(
            super::format_date("2026-01-30T10:00:00Z").as_deref(),
            Some("Jan 30, 2026")
        );
        assert_eq!(super::format_date("junk"), None);
        assert_eq!(super::ago(0, 30_000), "now");
        assert_eq!(super::ago(0, 3 * 3_600_000), "3h");
        assert_eq!(super::cap("web preview"), "Web preview");
        // The bundled notes parse into versions with New items.
        let notes = wraithgrid_core::release_notes::parse_whats_new(super::WHATS_NEW);
        assert!(notes
            .iter()
            .any(|n| !super::note_parts(&n.notes).added.is_empty()));
    }
}

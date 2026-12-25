//! The team's two asks as 2.16 draws them (`StartTeamDialog`, `StopTeamDialog` in
//! `TeamSection.tsx`, #255): "Start the team?" lists each agent that may not run (its provider
//! mark, role and account, and why, in amber) above Cancel / Start anyway; "Stop the team?"
//! says an agent is still working above Keep running / Stop team, the stop in the danger
//! colour. A `.dlg.w4` alertdialog: 440 wide, Esc or the quiet button keeps things as they are.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_i18n::t;

use crate::a11y::A11y as _;
use crate::dialogs::ModalFocus;
use crate::settings::screen::{
    button, dialog_body, dialog_foot, dialog_head, fa, mu, provider_logo, z, Btn,
};

/// One agent that may not run: its account's CLI and name when it has one, its role, why.
pub(super) struct WarnRow {
    pub cli: Option<String>,
    pub account: Option<String>,
    pub role: String,
    pub text: String,
}

/// Which ask it is.
pub(super) enum TeamAsk {
    Start(Vec<WarnRow>),
    Stop,
}

/// The answer: go ahead (start anyway, stop) or leave it.
pub(super) enum TeamAnswer {
    Go,
    Cancel,
}

pub(super) struct TeamDialog {
    ask: TeamAsk,
    focus: ModalFocus,
}

impl TeamDialog {
    pub(super) fn new(ask: TeamAsk) -> Self {
        TeamDialog {
            ask,
            focus: ModalFocus::new(),
        }
    }
}

impl EventEmitter<TeamAnswer> for TeamDialog {}

impl Render for TeamDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let theme = cx.theme().clone();
        let start = matches!(self.ask, TeamAsk::Start(_));
        let title = if start {
            t!("Start the team?")
        } else {
            t!("Stop the team?")
        };
        // `.hint` at 13px `--mu`.
        let lead = |t: &'static str| div().text_size(z(13.)).text_color(mu(cx)).child(t);
        let body = match &self.ask {
            // `.team-warns`: a row per agent, 8 apart; the account and the reason in
            // `.team-m` (11px mono `--fa`), the reason amber.
            TeamAsk::Start(rows) => dialog_body()
                .gap(z(10.))
                .child(lead(t!("Some agents may not run:")))
                .child(
                    div()
                        .id("team-warns")
                        .role(Role::List)
                        .flex()
                        .flex_col()
                        .gap(z(8.))
                        .children(rows.iter().enumerate().map(|(i, r)| {
                            let small = |t: String| {
                                div()
                                    .min_w(px(0.))
                                    .truncate()
                                    .font_family(crate::terminal::mono(cx))
                                    .text_size(z(12.))
                                    .text_color(fa(cx))
                                    .child(t)
                            };
                            div()
                                .id(SharedString::from(format!("team-warn-{i}")))
                                .role(Role::ListItem)
                                .flex()
                                .items_center()
                                .gap(z(8.))
                                .text_size(z(13.))
                                .when_some(r.cli.clone(), |d, cli| {
                                    d.child(provider_logo(
                                        &cli,
                                        r.account.as_deref().unwrap_or(""),
                                        13.,
                                        cx,
                                    ))
                                })
                                .child(div().flex_none().child(r.role.clone()))
                                .when_some(r.account.clone(), |d, a| d.child(small(a)))
                                .child(div().flex_1())
                                .child(small(r.text.clone()).text_color(theme.warning))
                        })),
                ),
            TeamAsk::Stop => dialog_body().child(lead(t!(
                "An agent is still working and will be stopped. Its chat goes to History."
            ))),
        };
        let (keep, go) = if start {
            (t!("Cancel"), t!("Start anyway"))
        } else {
            (t!("Keep running"), t!("Stop team"))
        };
        let foot = dialog_foot()
            .child(
                button("team-ask-keep", keep, None, Btn::Ghost, false, true, cx)
                    .tab_ring(theme.link)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(TeamAnswer::Cancel))),
            )
            .child(
                // `.btn` to start anyway; `.btn.dng` to stop.
                button(
                    "team-ask-go",
                    go,
                    None,
                    if start { Btn::Plain } else { Btn::Danger },
                    false,
                    true,
                    cx,
                )
                .tab_ring(theme.link)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(TeamAnswer::Go))),
            );
        div()
            .id("team-ask")
            .role(Role::AlertDialog)
            .aria_label(title)
            .track_focus(&focus)
            // `.dlg.w4`: 440 wide, radius 12, the 10% edge.
            .w(z(440.))
            .max_w(crate::page::fit(window))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(theme.popover)
            .shadow(crate::page::pop_shadow(cx))
            .text_size(z(14.))
            .text_color(theme.foreground)
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(TeamAnswer::Cancel);
                }
            }))
            .child(dialog_head(None, title))
            .child(body)
            .child(foot)
    }
}

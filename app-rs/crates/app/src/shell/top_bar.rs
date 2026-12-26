//! The top row over the panes (`TopBar.tsx`): on a screen, back to the project; on the project
//! page, Actions and "Open chats"; zoomed, the pane's place in the grid and Back to grid; in the
//! grid, the project link, the chat count, "+N hidden", the Git and Actions buttons and the
//! layout presets. At its end, the usage pill, the ⋯ menu (Keyboard shortcuts, Mods, Settings)
//! and the window buttons. With one pane on screen the pane's own header is the top row instead
//! (#89). Its empty space moves the window; its buttons never do.

use crate::tokens::cpx;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::ids::new_id;
use wraithgrid_core::layout::{
    build_preset, detect_preset, open_tab, pane_ids, show_tab, shown_layout, tab_ids, Preset,
};
use wraithgrid_core::types::ShortcutId;
use wraithgrid_i18n::{t, tn};

use super::icons::{glyph, small, z, Glyph};
use super::menu::MenuItem;
use super::sidebar::pal;
use super::{bounds_probe, Shell, TOP_ROW};
use crate::a11y::A11y as _;

/// A preset's icon: a small drawing of its cells.
pub(super) fn preset_glyph(p: Preset) -> Glyph {
    match p {
        Preset::One => Glyph::Preset1,
        Preset::Two => Glyph::Preset2,
        Preset::Four => Glyph::Preset4,
        Preset::Three => Glyph::Preset3,
        Preset::Six => Glyph::Preset6,
    }
}

/// What the ⋯ menu does (`utilityItems`); also the lone pane's ⋯ (#89).
#[derive(Clone, Copy)]
pub(super) enum UtilAct {
    Feedback,
    Shortcuts,
    Mods,
    Mcp,
    Settings,
}

/// "Usage" severity, as the pill colours it (`severity`).
fn severity(utilization: f64) -> u8 {
    if utilization >= 0.9 {
        2
    } else if utilization >= 0.7 {
        1
    } else {
        0
    }
}

impl Shell {
    /// Every screen and the project page closed: back to the grid.
    pub(super) fn back_to_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side_show_grid();
        self.close_modal(window, cx);
    }

    /// `applyPreset`: the shown panes, then the hidden ones, into the preset's cells.
    pub(super) fn apply_preset(&mut self, p: Preset, cx: &mut Context<Self>) {
        self.update(cx, |c| {
            let id = c.active_workspace.clone();
            let away = wraithgrid_core::windows::elsewhere_all(c);
            if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == id) {
                let ids: Vec<String> = w.panes.iter().map(|p| p.id.clone()).collect();
                let now = shown_layout(w.layout.as_ref(), &ids);
                let placed = tab_ids(now.as_ref());
                let hidden: Vec<String> = (ids.into_iter())
                    .filter(|p| !placed.contains(p) && !away.contains(p))
                    .collect();
                let new = || new_id("s");
                w.layout = Some(build_preset(p, now.as_ref(), &hidden, new));
            }
        });
        self.zoomed = None;
    }

    /// The panes no place has come back as tabs of the focused one, behind what it shows.
    fn show_all_panes(&mut self, cx: &mut Context<Self>) {
        let (away, focused) = (
            wraithgrid_core::windows::elsewhere_all(self.config()),
            self.focused.clone(),
        );
        self.update(cx, |c| {
            let id = c.active_workspace.clone();
            let Some(w) = c.workspaces.iter_mut().find(|w| w.id == id) else {
                return;
            };
            let ids: Vec<String> = w.panes.iter().map(|p| p.id.clone()).collect();
            let mut now = shown_layout(w.layout.as_ref(), &ids);
            let front = pane_ids(now.as_ref());
            let placed = tab_ids(now.as_ref());
            for p in ids
                .iter()
                .filter(|p| !placed.contains(p) && !away.contains(*p))
            {
                now = Some(open_tab(now.as_ref(), p, None, focused.as_deref()));
            }
            for p in front {
                now = now.map(|l| show_tab(&l, &p));
            }
            w.layout = now;
        });
    }

    /// `toggleZoom`: the focused pane (else the first) alone, or back to the grid.
    pub(super) fn toggle_zoom(&mut self, pane: Option<String>, cx: &mut Context<Self>) {
        if self.zoomed.is_some() && (pane.is_none() || pane == self.zoomed) {
            self.zoomed = None;
            return cx.notify();
        }
        let ws = self.config().active();
        let ids: Vec<String> = ws.panes.iter().map(|p| p.id.clone()).collect();
        let target = pane.or_else(|| self.focused.clone()).or_else(|| {
            pane_ids(shown_layout(ws.layout.as_ref(), &ids).as_ref())
                .into_iter()
                .next()
        });
        if let Some(t) = target.filter(|t| ids.contains(t)) {
            self.zoomed = Some(t.clone());
            self.focused = Some(t);
            self.side_show_grid();
        }
        cx.notify();
    }

    /// The top row, unless one pane is on screen and its header is the row (#89).
    pub(super) fn top_row(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.tab_rows() {
            return None;
        }
        let p = pal(cx);
        let ws = self.config().active().clone();
        // What the grid shows: the saved layout, or an even grid when there is none.
        let ids: Vec<String> = ws.panes.iter().map(|p| p.id.clone()).collect();
        let shown_tree = shown_layout(ws.layout.as_ref(), &ids);
        let mut left: Vec<AnyElement> = vec![];
        let mut right: Vec<AnyElement> = vec![];
        let title = |t: String| {
            div()
                .flex_none()
                .text_size(z(14.))
                .font_weight(FontWeight::MEDIUM)
                .truncate()
                .child(t)
                .into_any_element()
        };
        let vsep = || {
            div()
                .flex_none()
                .w(px(1.))
                .h(z(22.))
                .bg(p.line)
                .into_any_element()
        };
        // Settings names its own screens (Accounts, MCP servers, Mods).
        let settings_title =
            (self.settings_view.as_ref()).map_or(t!("Settings"), |v| v.read(cx).title());
        let screen = [
            (self.settings_view.is_some(), settings_title),
            (self.accounts_view.is_some(), t!("Accounts")),
            (self.mods_view.is_some(), t!("Claude mods")),
            // These say their name on the page.
            (self.usage_view.is_some(), ""),
            (self.scheduled_view.is_some(), ""),
            (self.running.view.is_some(), ""),
            (self.race_view.is_some(), t!("Race")),
        ]
        .into_iter()
        .find_map(|(on, t)| on.then_some(t));
        if let Some(t) = screen {
            left.push(
                div()
                    .id("top-back")
                    .a11y_button(t!("Back to {name}", name = ws.name))
                    .tab_ring(p.acct)
                    .occlude()
                    .h(z(34.))
                    .px(z(8.))
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .rounded(crate::tokens::r2())
                    .text_size(z(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .child(crate::motion::glow(None, p.raise, crate::tokens::r2()))
                    .child(glyph(Glyph::Back, 16., p.mu, p.bg))
                    .child(ws.name.clone())
                    .on_click(cx.listener(|this, _, window, cx| this.back_to_grid(window, cx)))
                    .into_any_element(),
            );
            if !t.is_empty() {
                left.push(vsep());
                left.push(title(t.into()));
            }
        } else if self.project_view.is_some() {
            // The page itself says which project it is.
            left.extend(self.actions_button(false, window, cx));
            if !ws.panes.is_empty() {
                right.push(
                    super::ui_btn("top-open-chats", super::BtnKind::Plain, &p)
                        .a11y_button(t!("Open chats ({panes})", panes = ws.panes.len()))
                        .tab_ring(p.acct)
                        .child(t!("Open chats"))
                        .child(
                            div()
                                .min_w(z(18.))
                                .px(z(5.))
                                .flex()
                                .justify_center()
                                .rounded_full()
                                .bg(p.sel)
                                .text_size(z(12.))
                                .text_color(p.mu)
                                .child(ws.panes.len().to_string()),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.back_to_grid(window, cx)))
                        .into_any_element(),
                );
            }
        } else {
            left.push(self.project_link(&ws.id, &ws.name, cx));
            let empty = shown_tree.is_none();
            let n = ws.panes.len();
            // Narrow (#232): the count goes at 640px, the presets at 520px.
            let (chip, presets) = super::layout_menu::top_parts(self.main_width(window));
            // `.top-chip` (refresh.css): quiet text in the UI font.
            left.extend(chip.then(|| {
                div()
                    .flex_none()
                    .text_size(z(13.))
                    .text_color(p.fa)
                    .child(if empty {
                        t!("No chats yet").to_string()
                    } else {
                        tn!(n, "{n} chat", "{n} chats")
                    })
                    .into_any_element()
            }));
            let hidden = self.not_shown(tab_ids(shown_tree.as_ref()).len());
            left.extend(self.hidden_chip(hidden, cx));
            left.extend(self.git_button(false, window, cx));
            left.extend(self.actions_button(false, window, cx));
            if !empty {
                right.push(self.layout_presets(true, presets, cx));
            }
        }
        right.extend(self.utility_buttons(window, cx));
        if let Some(menu) = self.menu_button(window, cx) {
            left.insert(0, menu);
        }
        // On the window itself, over the sheet (refresh.css `.main > .top`): no fill, no rule.
        Some(
            self.drag_area(div().id("top-row"))
                .h(z(TOP_ROW))
                .flex_none()
                .flex()
                .items_center()
                .gap(z(8.))
                .pl(z(10.))
                .pr(z(4.))
                .text_color(p.tx)
                .children(left)
                .child(div().flex_1().h_full())
                .children(right)
                .into_any_element(),
        )
    }

    /// `ProjectLink`: back to the project's overview, under its name.
    pub(super) fn project_link(
        &mut self,
        ws_id: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let id = ws_id.to_string();
        div()
            .id("top-project")
            .a11y_button(t!("{name} project page", name = name))
            .tab_ring(p.acct)
            .occlude()
            .flex_none()
            .h(z(30.))
            .pl(z(4.))
            .pr(z(8.))
            .ml(z(-6.))
            .flex()
            .items_center()
            .gap(z(4.))
            .rounded(crate::tokens::r2())
            .cursor_pointer()
            .child(crate::motion::glow(None, p.hover, crate::tokens::r2()))
            .tooltip(|window, cx| {
                crate::tooltip::tip(t!("Project overview: open chats and history"))
                    .build(window, cx)
            })
            .child(glyph(Glyph::Back, 16., p.fa, p.bg))
            .child(
                div()
                    .text_size(z(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(name.to_string()),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_project_page(id.clone(), window, cx)
            }))
            .into_any_element()
    }

    /// How many of the project's panes no window shows, `shown` being on screen here.
    pub(super) fn not_shown(&self, shown: usize) -> usize {
        let away = wraithgrid_core::windows::elsewhere_all(self.config());
        let panes = &self.config().active().panes;
        let mine = panes.iter().filter(|p| !away.contains(&p.id)).count();
        mine.saturating_sub(shown)
    }

    /// `HiddenChip`: panes left out of the layout, one click from coming back.
    pub(super) fn hidden_chip(
        &mut self,
        hidden: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if hidden == 0 {
            return None;
        }
        let p = pal(cx);
        Some(
            div()
                .id("top-hidden")
                .a11y_button(t!("Open {hidden} hidden chats as tabs", hidden = hidden))
                .tab_ring(p.acct)
                .occlude()
                .flex_none()
                .h(z(22.))
                .px(z(8.))
                .flex()
                .items_center()
                .rounded(crate::tokens::r3())
                .border_1()
                .border_color(p.line2)
                .bg(p.side)
                .text_size(z(12.))
                .text_color(p.mu)
                .cursor_pointer()
                .hover(|s| s.text_color(p.tx).border_color(p.acc))
                .tooltip(|window, cx| {
                    crate::tooltip::tip(t!("Open them as tabs")).build(window, cx)
                })
                .child(t!("+{n} hidden", n = hidden))
                .on_click(cx.listener(|this, _, _, cx| this.show_all_panes(cx)))
                .into_any_element(),
        )
    }

    /// `LayoutPresets`: the preset buttons, and with `zoom` the zoom button after them;
    /// without `presets` (a narrow top row) the zoom button alone.
    pub(super) fn layout_presets(
        &mut self,
        zoom: bool,
        presets: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let ws = self.config().active();
        let ids: Vec<String> = ws.panes.iter().map(|p| p.id.clone()).collect();
        let current = detect_preset(shown_layout(ws.layout.as_ref(), &ids).as_ref());
        let any = !ws.panes.is_empty();
        let seg = |id: SharedString, on: bool| {
            div()
                .id(id)
                .occlude()
                .h(z(26.))
                .min_w(z(30.))
                .px(z(7.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::tokens::r1())
                .cursor_pointer()
                .when(on, |d| d.bg(p.tx.opacity(0.1)))
                .when(!on, |d| {
                    d.child(crate::motion::glow(
                        None,
                        p.tx.opacity(0.06),
                        crate::tokens::r1(),
                    ))
                })
        };
        let shown = presets;
        let presets = Preset::ALL.map(|pr| {
            let on = current == Some(pr);
            seg(SharedString::from(format!("preset-{}", pr.slots())), on)
                .a11y_toggle(pr.label(), on)
                .tab_ring(p.acct)
                .tooltip(move |window, cx| crate::tooltip::tip(pr.label()).build(window, cx))
                .child(glyph(
                    preset_glyph(pr),
                    16.,
                    if on { p.tx } else { p.mu },
                    p.bg,
                ))
                .on_click(cx.listener(move |this, _, _, cx| this.apply_preset(pr, cx)))
        });
        let tip = t!(
            "Zoom focused pane ({togglezoom})",
            togglezoom = self.hint(ShortcutId::ToggleZoom)
        );
        // `.top .seg` (refresh.css): one soft fill holds the group; the current preset is a
        // slightly brighter thumb.
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(1.))
            .p(z(3.))
            .rounded(crate::tokens::r2())
            .bg(p.tx.opacity(0.06))
            .when(shown, |d| d.children(presets))
            .when(zoom, |d| {
                d.when(shown, |d| {
                    d.child(div().w(px(1.)).h(z(16.)).mx(z(3.)).bg(p.tx.opacity(0.13)))
                })
                .child(
                    seg("top-zoom".into(), false)
                        .a11y_button(tip.clone())
                        .tab_ring(p.acct)
                        .when(!any, |d| d.opacity(0.4))
                        .tooltip(move |window, cx| {
                            crate::tooltip::tip(tip.clone()).build(window, cx)
                        })
                        .child(glyph(Glyph::Zoom, 16., p.mu, p.bg))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_zoom(None, cx))),
                )
            })
            .into_any_element()
    }

    /// Usage, ⋯ and the window buttons, at the row's end.
    fn utility_buttons(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        // The status line says it already.
        if !self.status_line_on() {
            out.push(self.usage_pill(true, cx).into_any_element());
        }
        out.push(self.more_button("top-more", cx));
        out.extend(self.window_controls(window, cx));
        out
    }

    /// The ⋯ button: the More menu, right-aligned under it.
    pub(super) fn more_button(&mut self, id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let p = pal(cx);
        let open = self.utility_menu.is_some();
        let bounds = self.more_bounds.clone();
        div()
            .id(id)
            .a11y_button(t!("More"))
            .tab_ring(p.acct)
            .occlude()
            .flex_none()
            .size(z(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(crate::tokens::r2())
            .cursor_pointer()
            .when(open, |d| d.bg(p.tx.opacity(0.105)))
            .child(crate::motion::glow(
                None,
                p.tx.opacity(0.105),
                crate::tokens::r2(),
            ))
            .tooltip(|window, cx| crate::tooltip::tip(t!("More")).build(window, cx))
            .child(bounds_probe(self.more_bounds.clone()))
            .child(glyph(Glyph::More, 16., p.mu, p.bg))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if open {
                    this.close_menus(cx);
                    return;
                }
                this.close_menus(cx);
                let b = *bounds.borrow();
                let at = b.map_or(e.position() + point(cpx(-240.), cpx(16.)), |b| {
                    point(b.right() - cpx(260.), b.bottom() + cpx(6.))
                });
                this.utility_menu = Some(at);
                this.menu_opened(e.is_keyboard());
                cx.notify();
            }))
            .into_any_element()
    }

    /// Send feedback, Shortcuts, Mods and Settings (`utilityItems`).
    pub(super) fn utility_items<A>(
        &self,
        wrap: impl Fn(UtilAct) -> A,
        cx: &App,
    ) -> Vec<MenuItem<A>> {
        let p = pal(cx);
        vec![
            MenuItem::new(t!("Send feedback"), wrap(UtilAct::Feedback)).icon(small(
                Glyph::Feedback,
                p.mu,
                p.panel,
            )),
            MenuItem::new(t!("Keyboard shortcuts"), wrap(UtilAct::Shortcuts))
                .icon(small(Glyph::Keyboard, p.mu, p.panel))
                .kbd(self.hint(ShortcutId::Shortcuts)),
            MenuItem::new(t!("Claude mods"), wrap(UtilAct::Mods)).icon(small(
                Glyph::Mods,
                p.mu,
                p.panel,
            )),
            MenuItem::new(t!("MCP servers"), wrap(UtilAct::Mcp))
                .icon(crate::icons::named("Server", z(14.), p.mu).unwrap_or_else(svg)),
            MenuItem::new(t!("Settings"), wrap(UtilAct::Settings)).icon(small(
                Glyph::Settings,
                p.mu,
                p.panel,
            )),
        ]
    }

    pub(super) fn run_util(&mut self, act: UtilAct, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus(cx);
        match act {
            UtilAct::Feedback => self.open_feedback(window, cx),
            UtilAct::Shortcuts => self.toggle_shortcuts(window, cx),
            UtilAct::Mods => self.open_mods(window, cx),
            // MCP servers is a page of Settings here.
            UtilAct::Mcp => {
                self.open_settings(window, cx);
                if let Some(view) = self.settings_view.clone() {
                    view.update(cx, |s, cx| s.show_tab("mcp", cx));
                }
            }
            UtilAct::Settings => self.open_settings(window, cx),
        }
    }

    /// `limitAccountId`: the focused pane's account when its CLI reports limits, else the one
    /// new chats use, else the first such.
    fn limit_account(&self) -> Option<(String, bool)> {
        let c = self.config();
        let reports = |id: &str| c.account(id).is_some_and(|a| a.cli.spec().reports_limits);
        let focused = self.focused.as_ref().and_then(|f| {
            c.workspaces
                .iter()
                .flat_map(|w| &w.panes)
                .find(|p| &p.id == f)
        });
        if let Some(id) = focused
            .filter(|p| !p.shell)
            .and_then(|p| p.account_id.clone())
            .filter(|id| reports(id))
        {
            return Some((id, true));
        }
        c.settings
            .default_account_id
            .clone()
            .filter(|id| reports(id))
            .or_else(|| {
                c.accounts
                    .iter()
                    .find(|a| a.cli.spec().reports_limits)
                    .map(|a| a.id.clone())
            })
            .map(|id| (id, false))
    }

    /// `UsageButton`: the gauge and the session limit ("42%", "work · 42%"), else "Usage".
    /// Without `words` (a narrow lone chat, #232) the account's name is left to the tooltip.
    pub(super) fn usage_pill(&self, words: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = pal(cx);
        let c = self.config();
        let limit = self.limit_account();
        // Whose limit it is, when more than one account reports limits (same as the sidebar).
        let named = c
            .accounts
            .iter()
            .filter(|a| a.cli.spec().reports_limits)
            .count()
            > 1;
        let account = limit.as_ref().and_then(|(id, _)| c.account(id));
        let five = limit
            .as_ref()
            .and_then(|(id, _)| self.limits.get(id))
            .and_then(|l| {
                wraithgrid_usage::model::live_window(l.five_hour, wraithgrid_usage::now_ms())
            });
        let pct = five.map(|w| (w.utilization * 100.0).round() as i64);
        let sev = five.map_or(0, |w| severity(w.utilization));
        let color = match sev {
            2 => p.err,
            1 => p.warn,
            _ => p.mu,
        };
        let label = match (named, account, pct) {
            (n, a, Some(pct)) => {
                let who = a
                    .filter(|_| n)
                    .map_or(String::new(), |a| format!("{}: ", a.name));
                let whose = match (n, limit.as_ref().is_some_and(|(_, f)| *f)) {
                    (false, _) => String::new(),
                    (true, true) => format!(" {}", t!("(the focused chat’s account)")),
                    (true, false) => format!(" {}", t!("(the account new chats use)")),
                };
                t!(
                    "Usage: {who}{pct}% of the current session limit{whose}",
                    who = who,
                    pct = pct,
                    whose = whose
                )
            }
            (true, Some(a), None) => t!(
                "Usage: no limits from {name} yet (they show after its first chat turn)",
                name = a.name
            ),
            _ => t!("Usage").into(),
        };
        let on = self.usage_view.is_some();
        let tip = label.clone();
        div()
            .id("top-usage")
            .a11y_toggle(label, on)
            .tab_ring(p.acct)
            .occlude()
            .flex_none()
            .h(z(26.))
            .min_w(z(26.))
            .px(z(9.))
            .flex()
            .items_center()
            .gap(z(5.))
            .rounded_full()
            .cursor_pointer()
            .text_size(z(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if sev > 0 { color } else { p.mu })
            .when(on, |d| d.bg(p.hover).text_color(p.tx))
            .child(crate::motion::glow(None, p.hover, cpx(9999.)))
            .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
            .child(small(
                Glyph::Gauge,
                if sev > 0 { color } else { p.mu },
                p.bg,
            ))
            .map(|d| match (named, account) {
                // Narrow: the name and its dot go (`.u-pill-who` and the span after it).
                (true, Some(_)) if !words => d.child(pct.map_or("–".into(), |p| format!("{p}%"))),
                (true, Some(a)) => d
                    .child(
                        div()
                            .max_w(z(96.))
                            .truncate()
                            .text_color(p.mu)
                            .child(a.name.clone()),
                    )
                    .child("·")
                    .child(pct.map_or("–".into(), |p| format!("{p}%"))),
                _ => d.child(pct.map_or(t!("Usage").into(), |p| format!("{p}%"))),
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                if on {
                    this.back_to_grid(window, cx)
                } else {
                    this.open_usage(window, cx)
                }
            }))
    }

    /// The More menu (`UtilityButtons`), right-aligned under ⋯.
    pub(super) fn utility_menu_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let at = self.utility_menu?;
        let items = self.utility_items(|a| a, cx);
        let card = self.menu_card(
            "util-menu",
            t!("More"),
            items,
            Some(260.),
            |this, act, window, cx| this.run_util(act, window, cx),
            window,
            cx,
        );
        Some(self.menu_layer("utility-scrim", at, card, window, cx))
    }
}

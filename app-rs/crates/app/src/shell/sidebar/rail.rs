//! The icon rail (#291): the window's places down its left edge, always there. Projects (it
//! also shows and hides the list beside it), Scheduled, Running, Usage and Settings; at the
//! bottom the account. 44px, 30px buttons, 16px icons that go from faint to the text colour.

use super::*;
use crate::tokens::{radius, FILL, FILL2, PRESS, R2, RAIL};
use wraithgrid_i18n::t;

/// The folded rail closed: no button of it is pointed at any more.
pub(super) fn let_go() {
    for place in ["projects", "scheduled", "running", "usage", "settings"] {
        crate::motion::hover_gone(format!("rail-{place}"));
    }
}

/// Which rail button `view` lights.
fn place_of(view: &str) -> &'static str {
    match view {
        "scheduled" => "scheduled",
        "running" => "running",
        "usage" => "usage",
        // Accounts and Mods are pages of Settings' kind.
        "settings" | "accounts" | "mods" => "settings",
        _ => "projects",
    }
}

/// Under this window width (CSS px) the rail goes too: the menu button opens it with the list.
const FOLDED_PX: f32 = 620.;

impl Shell {
    /// The rail's width beside the panes, 0 while it is folded away.
    pub(in crate::shell) fn rail_width(&self, window: &Window) -> f32 {
        let width = f32::from(window.viewport_size().width) / self.zoom_scale();
        if width < FOLDED_PX {
            0.
        } else {
            RAIL
        }
    }

    /// The way to the rail and the list while both are folded.
    pub(in crate::shell) fn menu_button(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.rail_width(window) > 0. {
            return None;
        }
        let tip = t!("Menu").to_string();
        let open = self.sidebar.drawer;
        Some(
            self.bar_btn("rail-menu".into(), "List", tip, open, cx)
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(true, cx)))
                .into_any_element(),
        )
    }

    /// `narrow`: the list opens over the panes; `listed`: it shows now.
    pub(super) fn rail(
        &mut self,
        narrow: bool,
        listed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = pal(cx);
        let r2 = radius(R2);
        let here = place_of(self.side_view());
        let running = self.running_count(cx);
        let toggle = self.hint(ShortcutId::ToggleSidebar);
        let settings = self.hint(ShortcutId::Settings);
        let [k_projects, k_scheduled, k_running, k_usage] =
            super::super::PLACES.map(|id| self.hint(id));
        let keyed = |label: &str, k: &str| {
            if k.is_empty() {
                label.to_string()
            } else {
                format!("{label} ({k})")
            }
        };
        let item = |place: &'static str, g: Glyph, name: &'static str, tip: String| {
            let id = SharedString::from(format!("rail-{place}"));
            let on = here == place;
            let ink = if on {
                p.tx
            } else {
                crate::motion::hover_ink(id.clone(), crate::theme::faint(cx), p.tx)
            };
            let el = div()
                .id(id.clone())
                .tab_ring(p.acct)
                .a11y_toggle(name, on)
                .relative()
                .size(z(30.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(r2)
                .cursor_pointer()
                .active(move |s| s.bg(p.tx.opacity(PRESS)))
                .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                .child(glyph(g, 16., ink, p.side));
            crate::motion::hover_fill(
                el,
                id,
                on.then(|| p.tx.opacity(FILL2)),
                p.tx.opacity(if on { FILL2 } else { FILL }),
            )
        };
        let projects = if here != "projects" {
            keyed(t!("Projects"), &k_projects)
        } else if listed {
            keyed(t!("Hide projects"), &toggle)
        } else {
            keyed(t!("Show projects"), &toggle)
        };
        div()
            .flex_none()
            .h_full()
            .w(z(RAIL))
            .pt(z(5.))
            .pb(z(6.))
            .flex()
            .flex_col()
            .items_center()
            .gap(z(2.))
            .child(
                item("projects", Glyph::Folder, t!("Projects"), projects).on_click(cx.listener(
                    move |this, _, window, cx| {
                        if place_of(this.side_view()) == "projects" {
                            this.toggle_sidebar(narrow, cx);
                        } else {
                            this.back_to_grid(window, cx);
                            if !listed {
                                this.toggle_sidebar(narrow, cx);
                            }
                        }
                    },
                )),
            )
            .child(
                item(
                    "scheduled",
                    Glyph::Clock,
                    t!("Scheduled"),
                    keyed(t!("Scheduled chats"), &k_scheduled),
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_scheduled(window, cx))),
            )
            .child(
                item(
                    "running",
                    Glyph::Activity,
                    t!("Running"),
                    if running == 0 {
                        keyed(t!("Running"), &k_running)
                    } else {
                        let said = t!("Running ({running})", running = running);
                        keyed(&said, &k_running)
                    },
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_running(window, cx))),
            )
            .child(
                item(
                    "usage",
                    Glyph::Gauge,
                    t!("Usage"),
                    keyed(t!("Usage"), &k_usage),
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_usage(window, cx))),
            )
            .child(
                item(
                    "settings",
                    Glyph::Settings,
                    t!("Settings"),
                    keyed(t!("Settings"), &settings),
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
            )
            .child(div().flex_1())
            .child(self.account_switcher(window, cx))
    }

    /// The list's head: Search (chats, files, commands) and New chat.
    pub(super) fn list_head(&mut self, cx: &mut Context<Self>) -> Div {
        let p = pal(cx);
        let r2 = radius(R2);
        let ctl = crate::tokens::CTL * crate::theme::density(cx);
        let (new_hint, search_hint) = self.hints();
        let tip = t!("New chat ({new_hint})", new_hint = new_hint);
        let fa = crate::theme::faint(cx);
        let find = div()
            .id("side-search")
            .group("side-search")
            .tab_ring(p.acct)
            .a11y_button(t!("Search"))
            .flex_1()
            .min_w(px(0.))
            .h(z(ctl))
            .px(z(8.))
            .flex()
            .items_center()
            .gap(z(8.))
            .rounded(r2)
            .cursor_pointer()
            .text_size(z(crate::tokens::TEXT_UI))
            .text_color(fa)
            .child(glyph(Glyph::Search, 14., fa, p.side))
            .child(div().flex_1().min_w(px(0.)).truncate().child(t!("Search")))
            // The shortcut only while it is pointed at: the row is quiet otherwise.
            .child(
                div()
                    .opacity(0.)
                    .group_hover("side-search", |s| s.opacity(1.))
                    .child(kbd_el(search_hint, &p, cx)),
            );
        let new = div()
            .id("side-new-chat")
            .tab_ring(p.acct)
            .a11y_button(t!("New chat"))
            .flex_none()
            .size(z(ctl))
            .flex()
            .items_center()
            .justify_center()
            .rounded(r2)
            .cursor_pointer()
            .active(move |s| s.bg(p.tx.opacity(PRESS)))
            .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
            .child(glyph(
                Glyph::Compose,
                16.,
                crate::motion::hover_ink("side-new-chat", fa, p.tx),
                p.side,
            ));
        div()
            .flex_none()
            .h(z(40.))
            .pr(z(8.))
            .flex()
            .items_center()
            .gap(z(4.))
            .child(
                crate::motion::hover_fill(
                    find,
                    "side-search",
                    Some(p.tx.opacity(FILL)),
                    p.tx.opacity(FILL2),
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx))),
            )
            .child(
                crate::motion::hover_fill(new, "side-new-chat", None, p.tx.opacity(FILL))
                    .on_click(cx.listener(|this, _, window, cx| this.open_new_pane(window, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::place_of;

    #[core::prelude::v1::test]
    fn every_screen_lights_one_place() {
        for (view, place) in [
            ("grid", "projects"),
            ("project", "projects"),
            ("race", "projects"),
            ("scheduled", "scheduled"),
            ("running", "running"),
            ("usage", "usage"),
            ("settings", "settings"),
            ("accounts", "settings"),
            ("mods", "settings"),
        ] {
            assert_eq!(place_of(view), place, "{view}");
        }
    }
}

//! The 2.16 narrow-width rules for the top rows (`polish.css` `@container main`,
//! `refresh.css` `@container pane`, #232): the grid's top row drops its chat count at 640px
//! and its preset buttons at 520px; a lone chat's header folds the presets into one "Layout"
//! button with a menu (`LayoutMenu` in `TopBar.tsx`) at 1040px, and at 900px that button and
//! the usage pill keep only their icons. GPUI has no container queries, so the widths are
//! worked out from the window, the sidebar and the pane as last drawn.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::layout::{detect_preset, shown_layout, Preset};

use super::icons::{small, z, Glyph};
use super::menu::MenuItem;
use super::sidebar::pal;
use super::top_bar::preset_glyph;
use super::{bounds_probe, Shell};
use crate::a11y::A11y as _;

/// `.top-chip` hides at this width of the main column and below.
const CHIP_MIN: f32 = 640.;
/// The top row's preset buttons hide at this width and below (the zoom button stays).
const PRESETS_MIN: f32 = 520.;
/// A lone chat's presets fold into the Layout menu at this pane width and below.
const SOLO_MENU: f32 = 1040.;
/// Then the Layout button and the usage pill drop their words.
const SOLO_WORDS: f32 = 900.;
/// The menu's width (`width={200}`).
const MENU_W: f32 = 200.;

/// What the grid's top row shows at a main-column width: (the chat count, the presets).
pub(super) fn top_parts(main_w: f32) -> (bool, bool) {
    (main_w > CHIP_MIN, main_w > PRESETS_MIN)
}

/// What a lone chat's header shows at a pane width: (the Layout menu instead of the presets,
/// words on the Layout button and the usage pill).
pub(super) fn solo_parts(pane_w: f32) -> (bool, bool) {
    (pane_w <= SOLO_MENU, pane_w > SOLO_WORDS)
}

/// The Layout menu while open, at a point of the window, and where its button was drawn.
#[derive(Default)]
pub(super) struct LayoutMenu {
    at: Option<Point<Pixels>>,
    bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
}

impl Shell {
    /// `@container main`: the main column's width in CSS pixels, the window less the sidebar
    /// (its rail when collapsed or narrow) and the gaps around them.
    pub(super) fn main_width(&self, window: &Window) -> f32 {
        let zoom = self.config().settings.ui_zoom as f32;
        let width = f32::from(window.viewport_size().width) / zoom;
        let side = if width < 900. || self.config().settings.sidebar_collapsed {
            52.
        } else {
            self.config().settings.sidebar_width as f32
        };
        width - side - 3. * super::PANEL_GAP
    }

    /// `@container pane` for the lone chat: the main column less the Changes panel when it is
    /// open (worked out, not measured, so a resize takes effect in the same frame).
    pub(super) fn solo_width(&self, window: &Window) -> f32 {
        let changes = if self.changes.is_some() && self.side_view() == "grid" {
            // Drawn at window pixels (`px(width)`): in CSS pixels at the zoom.
            self.diff_drag
                .unwrap_or(self.config().settings.diff_width as f32)
                / self.config().settings.ui_zoom as f32
        } else {
            0.
        };
        self.main_width(window) - changes
    }

    /// The menu closed (with every other menu, `close_menus`); true when it was open.
    pub(super) fn close_layout_menu(&mut self) -> bool {
        self.layout_menu.at.take().is_some()
    }

    pub(super) fn layout_menu_open(&self) -> bool {
        self.layout_menu.at.is_some()
    }

    /// `LayoutMenu`: the current preset's icon and "Layout" (`words`), its menu of presets with
    /// the current one checked.
    pub(super) fn layout_menu_button(
        &mut self,
        words: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let ws = self.config().active();
        let ids: Vec<String> = ws.panes.iter().map(|p| p.id.clone()).collect();
        let current = detect_preset(shown_layout(ws.layout.as_ref(), &ids).as_ref());
        let label = match current {
            Some(c) => format!("Layout: {}", c.label()),
            None => "Layout".to_string(),
        };
        let open = self.layout_menu.at.is_some();
        let viewport = window.viewport_size();
        let menu = self.layout_menu.at.map(|at| {
            let items = Preset::ALL
                .iter()
                .map(|&pr| MenuItem {
                    checked: current == Some(pr),
                    ..MenuItem::new(pr.label(), pr).icon(small(preset_glyph(pr), p.mu, p.panel))
                })
                .collect();
            let card = self.menu_card(
                "layout-menu",
                "Layout",
                items,
                Some(MENU_W),
                |this, pr, _, cx| {
                    this.close_menus(cx);
                    this.apply_preset(pr, cx);
                },
                window,
                cx,
            );
            anchored()
                .position(at)
                .snap_to_window_with_margin(px(4.))
                .child(card)
        });
        let bounds = self.layout_menu.bounds.clone();
        let tip = label.clone();
        // `.top-git.lay-menu`: as the Git button.
        div()
            .id("layout-menu-button")
            .a11y_toggle(label, open)
            .tab_ring(p.acct)
            .occlude()
            .flex_none()
            .h(z(26.))
            .px(z(9.))
            .flex()
            .items_center()
            .gap(z(6.))
            .rounded(z(8.))
            .text_color(if open { p.tx } else { p.mu })
            .cursor_pointer()
            .when(open, |d| d.bg(p.tx.opacity(0.06)))
            .hover(|s| s.bg(p.tx.opacity(0.06)).text_color(p.tx))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(bounds_probe(self.layout_menu.bounds.clone()))
            .child(small(
                current.map_or(Glyph::Preset4, preset_glyph),
                p.mu,
                p.bg,
            ))
            .when(words, |d| {
                d.child(
                    div()
                        .font_family(crate::fonts::UI)
                        .text_size(z(13.))
                        .child("Layout"),
                )
            })
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if open {
                    this.close_menus(cx);
                    return;
                }
                this.close_menus(cx);
                let b = *bounds.borrow();
                // Right-aligned under the button (`r.right - 200`).
                let (right, bottom) = b.map_or((e.position().x, e.position().y + px(14.)), |b| {
                    (b.right(), b.bottom())
                });
                let w = z(MENU_W).to_pixels(window.rem_size());
                this.layout_menu.at = Some(point((right - w).max(px(8.)), bottom + px(6.)));
                this.menu_opened(e.is_keyboard());
                cx.notify();
            }))
            .when_some(menu, |d, menu| {
                // A scrim over the window closes the menu on any click outside it.
                d.child(
                    deferred(
                        anchored().position(point(px(0.), px(0.))).child(
                            div()
                                .id("layout-menu-scrim")
                                .occlude()
                                .w(viewport.width)
                                .h(viewport.height)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.close_menus(cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(|this, _, _, cx| {
                                        this.close_menus(cx);
                                    }),
                                )
                                .child(menu),
                        ),
                    )
                    .with_priority(3),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{solo_parts, top_parts};
    // `gpui_kit::*` brings gpui's `test` attribute; these are plain tests.
    use core::prelude::v1::test;

    #[test]
    fn the_top_row_drops_the_count_then_the_presets() {
        assert_eq!(top_parts(900.), (true, true));
        assert_eq!(top_parts(641.), (true, true));
        assert_eq!(top_parts(640.), (false, true));
        assert_eq!(top_parts(521.), (false, true));
        assert_eq!(top_parts(520.), (false, false));
    }

    #[test]
    fn a_lone_chat_folds_its_presets_then_drops_the_words() {
        assert_eq!(solo_parts(1200.), (false, true));
        assert_eq!(solo_parts(1040.), (true, true));
        assert_eq!(solo_parts(901.), (true, true));
        assert_eq!(solo_parts(900.), (true, false));
    }
}

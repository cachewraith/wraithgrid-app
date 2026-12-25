//! The layout menu at the end of the window's top right row (the presets, the current one
//! checked), and what the row of a page keeps in a narrow window (#232): it drops its chat
//! count at 640px and its preset buttons at 520px. GPUI has no container queries, so the
//! width is worked out from the window and the sidebar.

use crate::tokens::cpx;
use std::cell::RefCell;
use std::rc::Rc;
use wraithgrid_i18n::t;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::layout::{detect_preset, shown_layout, Preset};

use super::icons::{small, z, Glyph};
use super::menu::MenuItem;
use super::sidebar::pal;
use super::top_bar::preset_glyph;
use super::{bounds_probe, Shell};

/// `.top-chip` hides at this width of the main column and below.
const CHIP_MIN: f32 = 640.;
/// The top row's preset buttons hide at this width and below (the zoom button stays).
const PRESETS_MIN: f32 = 520.;
/// The menu's width (`width={200}`).
const MENU_W: f32 = 200.;

/// What the grid's top row shows at a main-column width: (the chat count, the presets).
pub(super) fn top_parts(main_w: f32) -> (bool, bool) {
    (main_w > CHIP_MIN, main_w > PRESETS_MIN)
}

/// The Layout menu while open, at a point of the window, and where its button was drawn.
#[derive(Default)]
pub(super) struct LayoutMenu {
    at: Option<Point<Pixels>>,
    bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
}

impl Shell {
    /// `@container main`: the main column's width in CSS pixels, the window less the rail, the
    /// list (when it shows beside the panes) and the gap at its right.
    pub(super) fn main_width(&self, window: &Window) -> f32 {
        let zoom = self.config().settings.ui_zoom as f32;
        let width = f32::from(window.viewport_size().width) / zoom;
        let side = if width < 900. || self.config().settings.sidebar_collapsed {
            0.
        } else {
            self.config().settings.sidebar_width as f32
        };
        width - self.rail_width(window) - side - super::PANEL_GAP
    }

    /// The menu closed (with every other menu, `close_menus`); true when it was open.
    pub(super) fn close_layout_menu(&mut self) -> bool {
        self.layout_menu.at.take().is_some()
    }

    pub(super) fn layout_menu_open(&self) -> bool {
        self.layout_menu.at.is_some()
    }

    /// The current preset's icon, its menu of presets with the current one checked.
    pub(super) fn layout_menu_button(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let ws = self.config().active();
        let ids: Vec<String> = ws.panes.iter().map(|p| p.id.clone()).collect();
        let current = detect_preset(shown_layout(ws.layout.as_ref(), &ids).as_ref());
        let label = match current {
            Some(c) => t!("Layout: {label}", label = c.label()),
            None => t!("Layout").to_string(),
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
                t!("Layout"),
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
                .snap_to_window_with_margin(cpx(4.))
                .child(card)
        });
        let bounds = self.layout_menu.bounds.clone();
        let name = match current.map(preset_glyph) {
            Some(Glyph::Preset1) => "Preset1",
            Some(Glyph::Preset2) => "Preset2",
            Some(Glyph::Preset3) => "Preset3",
            Some(Glyph::Preset6) => "Preset6",
            _ => "Preset4",
        };
        self.bar_btn("layout-menu-button".into(), name, label, open, cx)
            .relative()
            .child(bounds_probe(self.layout_menu.bounds.clone()))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if open {
                    this.close_menus(cx);
                    return;
                }
                this.close_menus(cx);
                let b = *bounds.borrow();
                // Right-aligned under the button (`r.right - 200`).
                let (right, bottom) = b.map_or((e.position().x, e.position().y + cpx(14.)), |b| {
                    (b.right(), b.bottom())
                });
                let w = z(MENU_W).to_pixels(window.rem_size());
                this.layout_menu.at = Some(point((right - w).max(cpx(8.)), bottom + cpx(6.)));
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
    use super::top_parts;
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
}

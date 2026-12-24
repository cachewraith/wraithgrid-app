//! The footer (`StatusBar.tsx`): "Updated to X · See what's new" once after an update,
//! "Update available", and the focus and shortcuts hints, at the bottom of the main card.
//! 11.5px; the update links in `--acct`, underlined on hover; keys 12px in the UI face, faint;
//! the hints go in a window 720px wide or less (`.sbar-hint`, polish.css).

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::types::ShortcutId;

use super::icons::z;
use super::sidebar::pal;
use super::{Shell, UpdateState};
use crate::a11y::A11y as _;

/// At this window width or less the bar keeps its counts and drops the hints.
const HINTS_MIN: f32 = 720.;

/// Whether the hints show in a window `width` px wide (CSS px, after the zoom).
fn hints_shown(width: f32) -> bool {
    width > HINTS_MIN
}

impl Shell {
    /// Shows Settings → About (what's new and the updater).
    pub(super) fn show_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
        if let Some(view) = self.settings_view.clone() {
            view.update(cx, |s, cx| s.show_tab("About", cx));
        }
    }

    pub(super) fn status_bar(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = pal(cx);
        let mac = cfg!(target_os = "macos");
        let sheet = self.hint(ShortcutId::Shortcuts);
        let focus = if mac { "⌘⌥Arrow" } else { "Ctrl+Alt+Arrow" };
        let available = match &*self.update.read() {
            UpdateState::Available(r) => Some(r.version.clone()),
            _ => None,
        };
        let zoom = self.config().settings.ui_zoom as f32;
        let hints = hints_shown(f32::from(window.viewport_size().width) / zoom);
        // `.sbar .upd`: the accent's text color, underlined on hover.
        let link = |id: &'static str, label: String| {
            div()
                .id(id)
                .a11y_button(label.clone())
                .tab_ring(p.acct)
                .px(z(4.))
                .py(px(2.))
                .rounded(z(4.))
                .cursor_pointer()
                .text_color(p.acct)
                .hover(|s| s.underline())
                .child(label)
        };
        // `kbd` in the bar: no frame, 12px in the UI face, faint.
        let kbd = |k: String| div().text_size(z(12.)).text_color(p.fa).child(k);
        div()
            .min_h(z(28.))
            .flex_none()
            .px(z(12.))
            .flex()
            .items_center()
            .gap(z(14.))
            .text_size(z(11.5))
            .text_color(p.mu)
            .child(div().flex_1())
            .when_some(self.updated_to.read().clone(), |d, v| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            link("sbar-updated", format!("Updated to {v} · See what’s new"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.updated_to.set(None);
                                    this.show_updates(window, cx);
                                })),
                        )
                        .child(
                            div()
                                .id("sbar-updated-x")
                                .a11y_button("Dismiss")
                                .tab_ring(p.acct)
                                .px(z(4.))
                                .rounded(z(4.))
                                .text_color(p.fa)
                                .cursor_pointer()
                                .hover(|s| s.text_color(p.tx))
                                .child("×")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.updated_to.set(None);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when_some(available, |d, v| {
                d.child(
                    link("sbar-available", format!("Update available: {v}"))
                        .on_click(cx.listener(|this, _, window, cx| this.show_updates(window, cx))),
                )
            })
            .when(hints, |d| {
                d.child(format!("{focus} focus")).child(
                    div()
                        .id("sbar-shortcuts")
                        .a11y_button("All shortcuts")
                        .tab_ring(p.acct)
                        .flex()
                        .items_center()
                        .gap(z(6.))
                        .px(z(4.))
                        .py(px(2.))
                        .rounded(z(4.))
                        .cursor_pointer()
                        .hover(|s| s.text_color(p.tx))
                        .when(!sheet.is_empty(), |d| d.child(kbd(sheet.clone())))
                        .child("All shortcuts")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_shortcuts(window, cx)),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::hints_shown;

    #[test]
    fn hints_go_at_720px_or_less() {
        assert!(hints_shown(1200.));
        assert!(hints_shown(721.));
        assert!(!hints_shown(720.));
        assert!(!hints_shown(500.));
    }
}

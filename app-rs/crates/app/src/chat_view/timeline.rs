//! A run of steps folded into one line (#181): "Ran 3 commands, read 1 file" with a chevron;
//! it opens the run's rows under it.

use super::cards::CardHost as _;
use super::steps::RunHead;
use super::ChatView;
use crate::tokens::cpx;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

impl ChatView {
    /// The folded run as one line: what it did, what failed, a chevron; it opens the run.
    pub(super) fn run_line(&self, ix: usize, h: &RunHead, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let id = self.thread.items[ix].id().to_string();
        let key = format!("run:{id}");
        let fa = crate::theme::faint(cx);
        let (fill, tx) = (theme.foreground.opacity(0.06), theme.foreground);
        // `.ct-sum`: "label, <em>N failed</em>" on one ellipsized line, the whole of it as the
        // title; `--tx` while hovered or open.
        let tip: SharedString = if h.failed.is_empty() {
            h.label.clone().into()
        } else {
            format!("{}, {}", h.label, h.failed).into()
        };
        let sum = {
            let text = tip.clone();
            let red = (
                h.label.len() + 2..text.len(),
                HighlightStyle {
                    color: Some(theme.danger),
                    ..Default::default()
                },
            );
            div().min_w_0().truncate().child(if h.failed.is_empty() {
                StyledText::new(text)
            } else {
                StyledText::new(text).with_highlights(vec![red])
            })
        };
        div()
            .id(SharedString::from(format!("runl-{id}")))
            .role(Role::Button)
            .aria_label(h.label.clone())
            .aria_expanded(h.open)
            .relative()
            .h(cpx(super::cards::STEP_H * crate::theme::density(cx)))
            // The words start where the answers do; the fill goes past them.
            .mx(cpx(-super::cards::STEP_PAD))
            .px(cpx(super::cards::STEP_PAD))
            .flex()
            .items_center()
            .gap(cpx(6.))
            .rounded(crate::tokens::radius(crate::tokens::R2))
            .text_size(cpx(13.))
            .text_color(if h.open {
                theme.foreground
            } else {
                theme.muted_foreground
            })
            .cursor_pointer()
            .child(crate::motion::glow(
                None,
                fill,
                crate::tokens::radius(crate::tokens::R2),
            ))
            .hover(|d| d.text_color(tx))
            .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
            .child(sum)
            .child(super::ic::chevron(
                format!("{}-runchev-{ix}", self.pane_id),
                h.open,
                12.,
                fa,
            ))
            // `.ct-time` (`RunLine.tsx`): the run's total time once done, from 2s; 12px `--fa`
            // with tabular figures, 12px after the line (the row's 8px gap + 4px).
            .when(h.ms > 0, |d| {
                d.child(
                    div()
                        .flex_none()
                        .ml_auto()
                        .text_size(cpx(12.))
                        .text_color(fa)
                        .font_features(FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])))
                        .child(wraithgrid_chat::present::format_duration(h.ms as f64)),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_opened(&key, cx)))
            .into_any_element()
    }
}

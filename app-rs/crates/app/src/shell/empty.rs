//! A project with no panes (`EmptyState.tsx`, `.empty` in refresh.css): bottom-left where the
//! first message box will be, "No chats in {name}", New chat, or start from a layout: a preset
//! makes the slots, then New chat asks for the first one's account and folder.

use gpui_kit::*;
use wraithgrid_core::layout::{empty_slot_ids, Preset};

use super::icons::z;
use super::Shell;
use crate::dialogs::preset_icon;
use crate::page::{btn, pal, Btn};

impl Shell {
    fn start_from(&mut self, p: Preset, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_preset(p, cx);
        self.pending_slot = empty_slot_ids(self.config().active().layout.as_ref())
            .into_iter()
            .next();
        self.open_new_pane(window, cx);
    }

    pub(super) fn empty_project(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = pal(cx);
        let name = self.config().active().name.clone();
        let (hint, _) = self.hints();
        // `.btn.pri kbd`: the key hint on the button, in its text colour.
        let kbd = (!hint.is_empty()).then(|| {
            div()
                .px(z(5.))
                .rounded(z(4.))
                .border_1()
                .border_color(p.on_solid.opacity(0.3))
                .text_size(z(10.5))
                .line_height(relative(1.5))
                .font_family(crate::fonts::MONO)
                .text_color(p.on_solid)
                .child(hint.clone())
        });
        let new_chat = btn(
            "empty-new-pane",
            "New chat",
            Some("Plus"),
            Btn::Primary,
            false,
            true,
            cx,
        )
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(format!("New chat ({hint})"))
                .build(window, cx)
        })
        .children(kbd)
        .on_click(cx.listener(|this, _, window, cx| {
            this.pending_slot = None;
            this.open_new_pane(window, cx)
        }));
        let presets = Preset::ALL.map(|pr| {
            btn(
                SharedString::from(format!("start-{}", pr.slots())),
                pr.label(),
                Some(preset_icon(pr)),
                Btn::Ghost,
                false,
                true,
                cx,
            )
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(pr.label()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| this.start_from(pr, window, cx)))
        });
        // `.empty`: bottom-left, 24px in; `.empty-in`: at most 748px wide, centred.
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .p(z(24.))
            .child(
                div()
                    .w_full()
                    .max_w(z(748.))
                    .mx_auto()
                    .pb(z(12.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(z(4.))
                    .child(
                        div()
                            .text_size(z(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.tx)
                            .child(format!("No chats in {name}")),
                    )
                    .child(
                        div()
                            .mb(z(12.))
                            .text_size(z(13.))
                            .text_color(p.fa)
                            .child("A chat runs an agent in one folder, as the account you pick."),
                    )
                    .child(new_chat)
                    .child(
                        div()
                            .mt(z(14.))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(z(4.))
                            .gap_y(z(2.))
                            .text_size(z(13.))
                            .text_color(p.fa)
                            .child(div().mr(z(6.)).child("Or start from a layout"))
                            .children(presets),
                    ),
            )
            .into_any_element()
    }
}

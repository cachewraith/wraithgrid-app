//! A `select.inpt` for any view (#255): the choice on a soft fill with a down chevron, and once
//! clicked its options in a list under it (the system's `<select>` popup in 2.16). The view
//! keeps whether it is open; a click beside the list closes it. Used by the Accounts details'
//! Folder and the team agent form's Account, Effort and Mode.

use crate::tokens::cpx;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;
use crate::page::{pal, z};

/// The select `id` named `aria`, showing `options[current]`; `open` draws its list.
/// `on_open(view, open)` sets whether it is open, `on_pick(view, i)` takes a choice.
#[allow(clippy::too_many_arguments)]
pub fn select<V: 'static>(
    id: impl Into<SharedString>,
    aria: impl Into<SharedString>,
    options: Vec<String>,
    current: Option<usize>,
    open: bool,
    on_open: impl Fn(&mut V, bool, &mut Context<V>) + 'static,
    on_pick: impl Fn(&mut V, usize, &mut Context<V>) + 'static,
    window: &Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let id: SharedString = id.into();
    let p = pal(cx);
    let shown = current
        .and_then(|i| options.get(i).cloned())
        .unwrap_or_default();
    let on_open = Rc::new(on_open);
    let toggle = on_open.clone();
    let button = div()
        .id(id.clone())
        .role(Role::ComboBox)
        .aria_label(aria.into())
        .aria_expanded(open)
        .tab_ring(p.tx.opacity(0.5))
        .w_full()
        .h(z(34. * crate::theme::density(cx)))
        .pl(z(10.))
        .pr(z(10.))
        .flex()
        .items_center()
        .gap(z(8.))
        .rounded(crate::tokens::r2())
        .bg(if open { p.fill2 } else { p.fill })
        .text_size(z(13.))
        .cursor_pointer()
        .child(crate::motion::glow(None, p.fill2, crate::tokens::r2()))
        .on_click(cx.listener(move |this, _, _, cx| {
            toggle(this, !open, cx);
            cx.notify();
        }))
        .child(div().flex_1().min_w(px(0.)).truncate().child(shown))
        .children(crate::icons::named("Chevron", z(12.), p.mu).map(|i| {
            // Pointing down, as `select.inpt`'s arrow.
            i.with_transformation(Transformation::rotate(radians(std::f32::consts::FRAC_PI_2)))
        }));
    let on_pick = Rc::new(on_pick);
    let list = open.then(|| {
        let size = window.viewport_size();
        let items = options.into_iter().enumerate().map(|(i, label)| {
            let on = current == Some(i);
            let (on_pick, on_open) = (on_pick.clone(), on_open.clone());
            div()
                .id(SharedString::from(format!("{id}-opt-{i}")))
                .role(Role::ListBoxOption)
                .aria_label(label.clone())
                .aria_selected(on)
                .min_h(z(30.))
                .px(z(8.))
                .flex()
                .items_center()
                .gap(z(8.))
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .text_size(z(13.))
                .when(on, |d| d.bg(p.fill))
                .child(crate::motion::glow(None, p.fill2, crate::tokens::r2()))
                .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                .child(div().w(z(14.)).flex_none().when(on, |d| {
                    d.children(crate::icons::named("Check", z(13.), p.tx))
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    on_open(this, false, cx);
                    on_pick(this, i, cx);
                    cx.notify();
                }))
        });
        let list = div()
            .id(SharedString::from(format!("{id}-list")))
            .role(Role::ListBox)
            .occlude()
            .min_w(z(200.))
            .max_h(z(280.))
            .overflow_y_scroll()
            .mt(z(4.))
            .p(z(4.))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(p.panel)
            .shadow(crate::page::pop_shadow(cx))
            .children(items);
        let close = on_open.clone();
        div()
            .absolute()
            .left_0()
            .bottom_0()
            .child(
                deferred(
                    anchored().position(point(px(0.), px(0.))).child(
                        div()
                            .id(SharedString::from(format!("{id}-scrim")))
                            .occlude()
                            .w(size.width)
                            .h(size.height)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    close(this, false, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    ),
                )
                .with_priority(3),
            )
            .child(
                deferred(
                    anchored()
                        .snap_to_window_with_margin(cpx(8.))
                        // `refresh-pop` 130ms.
                        .child(crate::motion::rise_in(
                            list,
                            SharedString::from(format!("{id}-in")),
                            130,
                            4.,
                        )),
                )
                .with_priority(4),
            )
    });
    div()
        .relative()
        .w_full()
        .min_w(px(0.))
        .child(button)
        .children(list)
        .into_any_element()
}

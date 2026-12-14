//! The pieces Settings' own screens (Accounts, MCP servers, Mods) are drawn with, as the React
//! pages draw them (`.page`, `.pg-hd`, `.btn`, `.sgrp`, `.srow`, `.inpt`, `.dlg`, `.cm`): one
//! sheet, hairlines between rows, soft fills on controls, colour only for state.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;

/// CSS px that follow the app zoom.
pub(crate) fn z(v: f32) -> Rems {
    rems(v / 16.0)
}

/// `--fill`, `--fill2`, `--hair`, `--fa`, `--mu`, `--tx`.
pub(crate) fn fill(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.06)
}
pub(crate) fn fill2(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.105)
}
pub(crate) fn hair(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.08)
}
pub(crate) fn fa(cx: &App) -> Hsla {
    cx.theme().muted_foreground.opacity(0.78)
}
pub(crate) fn mu(cx: &App) -> Hsla {
    cx.theme().muted_foreground
}

/// A React `Icon<name>` at `size` CSS px in `color` (an empty box for an unknown name).
pub(crate) fn ic(name: &str, size: f32, color: Hsla) -> AnyElement {
    match crate::icons::react(name, z(size), color) {
        Some(svg) => svg.into_any_element(),
        None => div().size(z(size)).flex_none().into_any_element(),
    }
}

/// The page's scroller (`.set-view > .page`) with its column (`.page-in`, `.set`).
pub(crate) fn page(id: &'static str, max_w: f32, column: Div) -> Stateful<Div> {
    div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .pt(z(30.))
        .px(z(40.))
        .pb(z(64.))
        .child(column.w_full().max_w(z(max_w)))
}

/// `.pg-hd`: the title and its line on the left, the page's buttons on the right.
pub(crate) fn head(
    title: &'static str,
    lead: &'static str,
    acts: Vec<AnyElement>,
    cx: &App,
) -> Div {
    div()
        .flex()
        .items_start()
        .gap(z(24.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(z(22.))
                        .line_height(relative(1.25))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .mt(z(4.))
                        .max_w(z(520.))
                        .text_size(z(13.5))
                        .line_height(relative(1.5))
                        .text_color(fa(cx))
                        .child(lead),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(z(8.))
                .children(acts),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Btn {
    /// `.btn.pri`: the solid near-white.
    Solid,
    /// `.btn`: a soft fill.
    Plain,
    /// `.btn.gh`: no fill until hovered.
    Ghost,
    /// `.btn.dng`: the error colour, faintly.
    Danger,
}

/// A button (`.btn`); `small` is `.btn.sm`. A disabled one is dimmed and takes no clicks
/// (callers attach `on_click` only when enabled).
pub(crate) fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    icon: Option<&str>,
    kind: Btn,
    small: bool,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme().clone();
    let label: SharedString = label.into();
    let (f, f2) = (fill(cx), fill2(cx));
    let err = theme.danger;
    let (bg, fg) = match kind {
        Btn::Solid => (theme.primary, theme.primary_foreground),
        Btn::Plain => (f, theme.foreground),
        Btn::Ghost => (transparent_black(), theme.muted_foreground),
        Btn::Danger => (err.opacity(0.14), err),
    };
    let hover_bg = match kind {
        Btn::Solid => theme.primary_hover,
        Btn::Plain => f2,
        Btn::Ghost => f,
        Btn::Danger => err.opacity(0.22),
    };
    let tx = theme.foreground;
    div()
        .id(id.into())
        .a11y_button(label.clone())
        .flex_none()
        .h(z(if small { 26. } else { 36. }))
        .px(z(if small { 9. } else { 13. }))
        .flex()
        .items_center()
        .justify_center()
        .gap(z(6.))
        .rounded(z(8.))
        .bg(bg)
        .text_color(fg)
        .text_size(z(if small { 12. } else { 13. }))
        .font_weight(FontWeight::MEDIUM)
        .when_some(icon, |d, i| {
            d.child(ic(i, if small { 13. } else { 15. }, fg))
        })
        .child(label)
        .when(enabled, |d| {
            d.cursor_pointer().hover(move |d| {
                let d = d.bg(hover_bg);
                if kind == Btn::Ghost {
                    d.text_color(tx)
                } else {
                    d
                }
            })
        })
        .when(!enabled, |d| d.opacity(0.45))
}

/// A square icon button (`.icon-btn`): no fill until hovered.
pub(crate) fn icon_button(
    id: impl Into<SharedString>,
    icon: &str,
    label: impl Into<SharedString>,
    size: f32,
    cx: &App,
) -> Stateful<Div> {
    let f2 = fill2(cx);
    div()
        .id(id.into())
        .a11y_button(label.into())
        .flex_none()
        .size(z(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(z(8.))
        .cursor_pointer()
        .hover(move |d| d.bg(f2))
        .child(ic(icon, if size < 26. { 13. } else { 16. }, mu(cx)))
}

/// `.sgrp`: a group's heading above its rows.
pub(crate) fn group(title: &'static str) -> Div {
    div()
        .mt(z(30.))
        .pb(z(10.))
        .text_size(z(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

/// `.srow`: a hairline, the row's name and line, then what it holds under them.
pub(crate) fn srow(title: impl Into<SharedString>, ex: Option<SharedString>, cx: &App) -> Div {
    let title: SharedString = title.into();
    div()
        .pt(z(18.))
        .pb(z(20.))
        .border_t_1()
        .border_color(hair(cx))
        .flex()
        .flex_col()
        .gap(z(12.))
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(z(13.5))
                        .line_height(relative(1.35))
                        .child(title),
                )
                .when_some(ex, |d, ex| {
                    d.child(
                        div()
                            .mt(z(1.))
                            .text_size(z(12.5))
                            .line_height(relative(1.5))
                            .text_color(fa(cx))
                            .child(ex),
                    )
                }),
        )
}

/// `.hint`: a quiet line (13px, 1.6, `ui.css` 309).
pub(crate) fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(z(13.))
        .line_height(relative(1.6))
        .text_color(fa(cx))
        .child(text.into())
}

/// `.hint.err`.
pub(crate) fn err_line(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let text: SharedString = text.into();
    div()
        .id(id.into())
        .role(Role::Alert)
        .aria_label(text.clone())
        .text_size(z(13.))
        .line_height(relative(1.5))
        .text_color(cx.theme().danger)
        .child(text)
}

/// `.inpt`: a field on a soft fill, no border; `icon` sits at its left (a search field).
pub(crate) fn field(input: &Entity<InputState>, icon: Option<&str>, h: f32, cx: &App) -> Div {
    div()
        .h(z(h))
        .pl(z(if icon.is_some() { 9. } else { 4. }))
        .pr(z(4.))
        .flex()
        .items_center()
        .gap(z(2.))
        .rounded(z(8.))
        .bg(fill(cx))
        .text_size(z(13.))
        .when_some(icon, |d, i| d.child(ic(i, 13., fa(cx))))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(Input::new(input).appearance(false).small()),
        )
}

/// A field's label (`.lbl`: 13px, 500, the text colour; `parts.css` 621).
pub(crate) fn label(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(z(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().foreground)
        .child(text.into())
}

/// A name's first letter in a quiet circle (`Initial`).
pub(crate) fn initial(name: &str, size: f32, cx: &App) -> Div {
    let letter = name
        .trim()
        .chars()
        .find(|c| c.is_alphanumeric())
        .map_or("?".to_string(), |c| c.to_uppercase().to_string());
    let theme = cx.theme();
    div()
        .size(z(size))
        .flex_none()
        .rounded_full()
        .bg(fill(cx))
        .border_1()
        .border_color(theme.foreground.opacity(0.14))
        .flex()
        .items_center()
        .justify_center()
        .text_size(z((size * 0.46).round()))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.foreground)
        .child(letter)
}

/// Offline provider marks (`provider-logos.json`): body and view box.
fn provider_logos() -> &'static HashMap<String, (String, f64, f64)> {
    static LOGOS: OnceLock<HashMap<String, (String, f64, f64)>> = OnceLock::new();
    LOGOS.get_or_init(|| {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../assets/provider-logos.json"))
                .unwrap_or_default();
        v.as_object()
            .into_iter()
            .flatten()
            .filter_map(|(cli, logo)| {
                Some((
                    cli.clone(),
                    (
                        logo["body"].as_str()?.to_string(),
                        logo["width"].as_f64().unwrap_or(16.),
                        logo["height"].as_f64().unwrap_or(16.),
                    ),
                ))
            })
            .collect()
    })
}

thread_local! {
    static LOGO_IMAGES: RefCell<HashMap<String, Arc<Image>>> = RefCell::new(HashMap::new());
}

/// A CLI's mark in its own colours (`ProviderLogo`), the name's letter when it has none. A
/// brand mark is not a stroke icon: it is drawn as the sidebar draws it.
pub(crate) fn provider_logo(cli: &str, name: &str, size: f32, cx: &App) -> AnyElement {
    let Some((body, w, h)) = provider_logos().get(cli) else {
        return initial(name, size, cx).into_any_element();
    };
    let c = Rgba::from(cx.theme().foreground);
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let color = format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b));
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="32" height="32" viewBox="0 0 {w} {h}">{}</svg>"#,
        body.replace("currentColor", &color)
    );
    let image = LOGO_IMAGES.with(|m| {
        m.borrow_mut()
            .entry(svg.clone())
            .or_insert_with(|| Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))
            .clone()
    });
    img(image).size(z(size)).flex_none().into_any_element()
}

/// A dialog over the window (`.dlg`): a dimmed backdrop that closes it when clicked, the
/// frame at the overlay's top gap. Drawn above the page it belongs to.
pub(crate) fn dialog_layer(
    id: &'static str,
    title: impl Into<SharedString>,
    width: f32,
    body: Vec<AnyElement>,
    on_close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let size = window.viewport_size();
    let theme = cx.theme();
    let room = (size.height - px(128.)).max(px(160.));
    let frame = div()
        .id(id)
        .a11y_dialog(title)
        .occlude()
        .w(z(width))
        .max_h(room)
        .overflow_y_scroll()
        .flex()
        .flex_col()
        // `.dlg`: `--pop-r`, no border but the 10% edge ring (`parts.css` 546).
        .rounded(z(12.))
        .border_1()
        .border_color(theme.foreground.opacity(0.1))
        .bg(theme.popover)
        .shadow_lg()
        .text_size(z(13.))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(body);
    deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id(SharedString::from(format!("{id}-backdrop")))
                .occlude()
                .w(size.width)
                .h(size.height)
                .flex()
                .flex_col()
                .items_center()
                .pt(px(64.))
                // `.scrim`: `--bg2` at 55%; light themes a soft grey (`parts.css` 685).
                .bg(if theme.mode.is_dark() {
                    theme.background.opacity(0.55)
                } else {
                    hsla(240. / 360., 0.06, 0.125, 0.24)
                })
                .on_mouse_down(MouseButton::Left, on_close)
                .child(crate::motion::rise_in(frame, id, 220, 6.)),
        ),
    )
    .with_priority(2)
    .into_any_element()
}

/// `.dlg-hd`: the title (with what sits above it), padded as the React dialog is
/// (`ui.css` 536: 24 24 8; the title 17px, -0.012em, `parts.css` 606).
pub(crate) fn dialog_head(top: Option<AnyElement>, title: impl Into<SharedString>) -> Div {
    div()
        .pt(z(24.))
        .pb(z(8.))
        .px(z(24.))
        .flex()
        .flex_col()
        .children(top)
        .child(
            div()
                .text_size(z(17.))
                .line_height(relative(1.4))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
}

/// `.dlg-bd` (`ui.css` 544: 16 24 24, 24 between its parts).
pub(crate) fn dialog_body() -> Div {
    div()
        .pt(z(16.))
        .px(z(24.))
        .pb(z(24.))
        .flex()
        .flex_col()
        .gap(z(24.))
}

/// `.dlg-ft`: its buttons at the right (`parts.css` 611: 4 24 18, no rule).
pub(crate) fn dialog_foot() -> Div {
    div()
        .pt(z(4.))
        .px(z(24.))
        .pb(z(18.))
        .flex()
        .items_center()
        .justify_end()
        .gap(z(8.))
}

/// One entry of a context menu (`.cm-it`).
pub(crate) struct MenuItem {
    pub label: SharedString,
    pub icon: &'static str,
    pub danger: bool,
    pub enabled: bool,
    /// A hairline above it; `heading` a quiet title under that line.
    pub divider: bool,
    pub heading: Option<&'static str>,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>, icon: &'static str) -> Self {
        MenuItem {
            label: label.into(),
            icon,
            danger: false,
            enabled: true,
            divider: false,
            heading: None,
        }
    }
}

/// A context menu (`ContextMenu`) at `at`, `width` wide, over a scrim that closes it.
/// `on_pick` gets the index of the item chosen.
#[allow(clippy::too_many_arguments)]
pub(crate) fn menu_layer<V: 'static>(
    id: &'static str,
    label: impl Into<SharedString>,
    at: Point<Pixels>,
    width: f32,
    items: Vec<MenuItem>,
    on_pick: impl Fn(&mut V, usize, &mut Window, &mut Context<V>) + 'static,
    on_close: impl Fn(&mut V, &mut Context<V>) + 'static,
    window: &Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let size = window.viewport_size();
    let f = fill2(cx);
    let on_pick = std::rc::Rc::new(on_pick);
    let on_close = std::rc::Rc::new(on_close);
    let mut list: Vec<AnyElement> = vec![];
    for (i, it) in items.into_iter().enumerate() {
        if it.divider && i > 0 {
            list.push(
                div()
                    .h(px(1.))
                    .my(z(4.))
                    .mx(z(4.))
                    .bg(hair(cx))
                    .into_any_element(),
            );
        }
        if let Some(h) = it.heading {
            list.push(
                div()
                    .px(z(8.))
                    .pt(z(2.))
                    .pb(z(2.))
                    .text_size(z(11.5))
                    .text_color(fa(cx))
                    .child(h)
                    .into_any_element(),
            );
        }
        let color = if it.danger {
            theme.danger
        } else {
            theme.foreground
        };
        let pick = on_pick.clone();
        list.push(
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .role(Role::MenuItem)
                .aria_label(it.label.clone())
                .h(z(30.))
                .px(z(8.))
                .flex()
                .items_center()
                .gap(z(9.))
                .rounded(z(6.))
                .text_size(z(13.))
                .text_color(color)
                .child(ic(it.icon, 13., if it.danger { color } else { mu(cx) }))
                .child(div().flex_1().truncate().child(it.label))
                .when(it.enabled, |d| {
                    d.cursor_pointer()
                        .hover(move |d| d.bg(f))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            pick(this, i, window, cx);
                            cx.notify();
                        }))
                })
                .when(!it.enabled, |d| d.opacity(0.45))
                .into_any_element(),
        );
    }
    let menu = div()
        .id(id)
        .role(Role::Menu)
        .aria_label(label.into())
        .occlude()
        .absolute()
        .left(at.x.min(size.width - z(width + 8.).to_pixels(window.rem_size())))
        .top(at.y.min(size.height - px(320.)).max(px(8.)))
        .w(z(width))
        .p(z(4.))
        .flex()
        .flex_col()
        .rounded(z(10.))
        .border_1()
        .border_color(theme.foreground.opacity(0.1))
        .bg(theme.popover)
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .children(list);
    let (c1, c2) = (on_close.clone(), on_close);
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
                        c1(this, cx);
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, _, cx| {
                        c2(this, cx);
                        cx.notify();
                    }),
                )
                .child(menu),
        ),
    )
    .with_priority(3)
    .into_any_element()
}

/// `.seg`: one track (the text colour at 6%, radius 9, 3px in, 2 between its buttons).
pub(crate) fn seg_track(cx: &App) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(z(2.))
        .p(z(3.))
        .rounded(z(9.))
        .bg(fill(cx))
}

/// `.seg-btn` in a `seg_track`: 28px, no fill until chosen (the text colour at 10%), `--mu`
/// words that turn `--tx` under the pointer.
pub(crate) fn seg_item(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let theme = cx.theme();
    let tx = theme.foreground;
    div()
        .id(id.into())
        .role(Role::RadioButton)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .min_h(z(28.))
        .px(z(8.))
        .flex()
        .items_center()
        .justify_center()
        .gap(z(6.))
        .rounded(z(6.5))
        .text_size(z(13.))
        .cursor_pointer()
        .when(on, |d| d.bg(theme.foreground.opacity(0.1)))
        .text_color(if on { tx } else { theme.muted_foreground })
        .when(!on, |d| d.hover(move |d| d.text_color(tx)))
        .child(label)
}

/// A chip choice (`.rchip`): a soft fill, the chosen one on a stronger fill.
pub(crate) fn seg_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
    cx: &App,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let (f, f2) = (fill(cx), fill2(cx));
    let theme = cx.theme();
    div()
        .id(id.into())
        .a11y_toggle(label.clone(), on)
        .h(z(30.))
        .px(z(10.))
        .flex()
        .items_center()
        .gap(z(6.))
        .rounded(z(8.))
        .text_size(z(13.))
        .cursor_pointer()
        .bg(if on { f2 } else { f })
        .text_color(if on {
            theme.foreground
        } else {
            theme.muted_foreground
        })
        .when(!on, |d| d.hover(move |d| d.bg(f2)))
        .child(label)
}

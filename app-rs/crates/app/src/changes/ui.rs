//! The Changes panel's colours under the CSS names (`--tx`, `--fa`, `--hair` …) and its small
//! controls: the segmented switch (`.seg`), buttons (`.btn sm`, `pri`, `gh`, `dng`), icon
//! buttons (`.icon-btn sm`), the include box and the `+3 −1` counts. One sheet, hairlines,
//! colour only for state.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;

/// CSS px that follow the app zoom.
pub fn z(v: f32) -> Rems {
    rems(v / 16.0)
}

#[derive(Clone, Copy)]
pub struct Pal {
    pub tx: Hsla,
    pub mu: Hsla,
    pub fa: Hsla,
    pub hair: Hsla,
    pub line: Hsla,
    pub fill: Hsla,
    pub fill2: Hsla,
    pub raise: Hsla,
    pub hover: Hsla,
    pub bg: Hsla,
    pub code: Hsla,
    pub ok: Hsla,
    pub err: Hsla,
    pub warn: Hsla,
    pub cy: Hsla,
    /// `--acc` and `--acct`.
    pub acc: Hsla,
    pub acct: Hsla,
    pub solid: Hsla,
    pub on_solid: Hsla,
    /// `--dadd-bg`, `--ddel-bg`, and `--dadd`, `--ddel` (Settings → Diff colors).
    pub add_bg: Hsla,
    pub del_bg: Hsla,
    pub dadd: Hsla,
    pub ddel: Hsla,
}

pub fn pal(cx: &App) -> Pal {
    let t = cx.theme();
    let diff = crate::theme::diff_ink(cx);
    Pal {
        tx: t.foreground,
        mu: t.muted_foreground,
        fa: t.muted_foreground.opacity(0.72),
        hair: t.foreground.opacity(0.08),
        line: t.border,
        fill: t.foreground.opacity(0.06),
        fill2: t.foreground.opacity(0.105),
        raise: t.muted,
        hover: t.secondary,
        bg: t.background,
        code: crate::theme::chat_colors(cx).code_block,
        ok: t.success,
        err: t.danger,
        warn: t.warning,
        cy: t.info,
        acc: t.caret,
        acct: t.link,
        solid: t.primary,
        on_solid: t.primary_foreground,
        add_bg: diff.add_bg,
        del_bg: diff.del_bg,
        dadd: diff.add,
        ddel: diff.del,
    }
}

/// A React `Icon<name>` (`icons.tsx`), `small` (14 px) or 16 px.
pub fn icon(name: &str, small: bool, color: Hsla) -> AnyElement {
    let size = z(if small { 14. } else { 16. });
    match crate::icons::react(name, size, color) {
        Some(svg) => svg.into_any_element(),
        None => div().size(size).flex_none().into_any_element(),
    }
}

/// `.seg`: the soft track the segmented buttons sit in.
pub fn seg(id: impl Into<SharedString>, p: &Pal) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .flex_none()
        .gap(px(2.))
        .p(z(3.))
        .rounded(z(9.))
        .bg(p.tx.opacity(0.06))
}

/// `.seg-btn`: `on` is the chosen one.
pub fn seg_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
    pad: f32,
    size: f32,
    p: &Pal,
) -> Stateful<Div> {
    let label = label.into();
    let tx = p.tx;
    div()
        .id(id.into())
        .role(Role::Tab)
        .aria_label(label.clone())
        .aria_selected(on)
        .h(z(28.))
        .px(z(pad))
        .flex()
        .items_center()
        .justify_center()
        .rounded(z(6.5))
        .text_size(z(size))
        .cursor_pointer()
        .text_color(if on { p.tx } else { p.mu })
        .when(on, |d| d.bg(p.tx.opacity(0.1)))
        .hover(move |s| s.text_color(tx))
        .child(label)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    /// `.btn`: a soft fill.
    Plain,
    /// `.btn.pri`: the solid near-white one.
    Pri,
    /// `.btn.gh`: no fill until hovered.
    Ghost,
    /// `.btn.dng`: a red tint.
    Danger,
}

/// `.btn.sm`. A disabled one is dimmed and takes no clicks (callers attach `on_click` only
/// when enabled).
pub fn btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    kind: Btn,
    enabled: bool,
    p: &Pal,
) -> Stateful<Div> {
    let label = label.into();
    let (bg, fg, hover_bg, hover_fg) = match kind {
        Btn::Plain => (Some(p.fill), p.tx, Some(p.fill2), p.tx),
        Btn::Pri => (
            Some(p.solid),
            p.on_solid,
            Some(p.solid.blend(p.bg.opacity(0.12))),
            p.on_solid,
        ),
        Btn::Ghost => (None, p.mu, Some(p.fill), p.tx),
        Btn::Danger => (
            Some(p.err.opacity(0.14)),
            p.err.blend(p.tx.opacity(0.18)),
            Some(p.err.opacity(0.22)),
            p.err.blend(p.tx.opacity(0.18)),
        ),
    };
    // A disabled button fades as one piece (CSS `opacity` on the element): GPUI would fade
    // the fill and the text each on their own, so mix them onto the sheet here.
    let (bg, fg) = if enabled {
        (bg, fg)
    } else {
        let surface = bg.map_or(p.bg, |b| p.bg.blend(b));
        (
            Some(p.bg.blend(surface.opacity(0.5))),
            p.bg.blend(surface.blend(fg).opacity(0.5)),
        )
    };
    div()
        .id(id.into())
        .a11y_button(label.clone())
        .flex_none()
        .h(z(32.))
        .px(z(9.))
        .flex()
        .items_center()
        .justify_center()
        .gap(z(6.))
        .rounded(z(8.))
        .text_size(z(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when_some(bg, |d, bg| d.bg(bg))
        .when(enabled, |d| {
            d.cursor_pointer().hover(move |s| {
                let s = s.text_color(hover_fg);
                match hover_bg {
                    Some(b) => s.bg(b),
                    None => s,
                }
            })
        })
        .child(label)
}

/// `.icon-btn.sm`: 24 px, a React icon, a label for screen readers and a tooltip.
pub fn icon_btn(
    id: impl Into<SharedString>,
    name: &str,
    label: impl Into<SharedString>,
    enabled: bool,
    p: &Pal,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let fill2 = p.fill2;
    let tip = label.clone();
    div()
        .id(id.into())
        .a11y_button(label)
        .size(z(24.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(z(8.))
        .when(!enabled, |d| d.opacity(0.55))
        .when(enabled, |d| d.cursor_pointer().hover(move |s| s.bg(fill2)))
        .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
        .child(icon(name, true, p.mu))
}

/// The include box (`.df-inc`, `input[type=checkbox]`): a ring when off, the solid fill with
/// a check when on.
pub fn checkbox(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
    p: &Pal,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .role(Role::CheckBox)
        .aria_label(label.into())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .size(z(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(z(5.))
        .cursor_pointer()
        .when(on, |d| d.bg(p.solid))
        .when(!on, |d| d.border(px(1.5)).border_color(p.tx.opacity(0.32)))
        .when(on, |d| {
            d.child(match crate::icons::react("Check", z(12.), p.on_solid) {
                Some(svg) => svg.into_any_element(),
                None => div().into_any_element(),
            })
        })
}

/// `+12 −3` (`.df-n`): the added count green, the removed red.
pub fn counts(added: usize, removed: usize, p: &Pal) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(z(4.))
        .text_size(z(13.))
        .whitespace_nowrap()
        .child(div().text_color(p.dadd).child(format!("+{added}")))
        .child(div().text_color(p.ddel).child(format!("\u{2212}{removed}")))
}

/// How many comments a closed file has, beside its counts.
pub fn comment_count(n: usize, p: &Pal) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(z(3.))
        .text_size(z(13.))
        .text_color(p.mu)
        .child(icon("Chat", true, p.mu))
        .child(n.to_string())
}

/// `.dp-empty`: a centred, faint line.
pub fn empty(text: impl Into<SharedString>, p: &Pal) -> Div {
    div()
        .w_full()
        .px(z(8.))
        .py(z(24.))
        .text_center()
        .text_size(z(12.5))
        .line_height(z(19.))
        .text_color(p.fa)
        .child(text.into())
}

/// `.hint`: 13 px faint text, line-height 1.6 (ui.css over base.css); red when `err`.
pub fn hint(text: impl Into<SharedString>, err: bool, p: &Pal) -> Div {
    div()
        .text_size(z(13.))
        .line_height(z(20.8))
        .text_color(if err { p.err } else { p.fa })
        .child(text.into())
}

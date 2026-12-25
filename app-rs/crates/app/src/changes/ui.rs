//! The Changes panel's colours under the CSS names (`--tx`, `--fa`, `--hair` …) and its small
//! controls: the segmented switch (`.seg`), buttons (`.btn sm`, `pri`, `gh`, `dng`), icon
//! buttons (`.icon-btn sm`), the include box and the `+3 −1` counts. One sheet, hairlines,
//! colour only for state.

use crate::a11y::A11y as _;
use crate::tokens::cpx;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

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

impl Pal {
    /// What its buttons are drawn with.
    fn inks(&self) -> crate::page::Inks {
        crate::page::Inks {
            tx: self.tx,
            mu: self.mu,
            solid: self.solid,
            solid_hover: self.solid.blend(self.bg.opacity(0.12)),
            on_solid: self.on_solid,
            danger: self.err.blend(self.tx.opacity(0.18)),
            dens: 1.,
        }
    }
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
    match crate::icons::named(name, size, color) {
        Some(svg) => svg.into_any_element(),
        None => div().size(size).flex_none().into_any_element(),
    }
}

/// The one quiet line over a tab's content.
pub fn bar() -> Div {
    div()
        .flex_none()
        .min_h(z(36.))
        .pl(z(8.))
        .pr(z(8.))
        .pt(z(2.))
        .pb(z(6.))
        .flex()
        .items_center()
        .gap(z(4.))
        .text_size(z(13.))
}

/// A word with a chevron that opens a choice under itself: `open` gets its bottom left and
/// whether a key opened it.
pub fn chip(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    name: &str,
    p: &Pal,
    open: impl Fn(Point<Pixels>, bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label: SharedString = label.into();
    let r = crate::tokens::radius(crate::tokens::R2);
    let (tx, press) = (p.tx, p.tx.opacity(crate::tokens::PRESS));
    let drawn = std::rc::Rc::new(std::cell::Cell::new(None::<Bounds<Pixels>>));
    let seen = drawn.clone();
    div()
        .id(id.into())
        .a11y_button(format!("{name}: {label}"))
        .tab_ring(p.acct)
        .relative()
        .flex_shrink(1.)
        .min_w(px(0.))
        .h(z(crate::tokens::CTL))
        .px(z(7.))
        .flex()
        .items_center()
        .gap(z(5.))
        .rounded(r)
        .text_size(z(13.))
        .text_color(p.mu)
        .cursor_pointer()
        .hover(move |s| s.text_color(tx))
        .active(move |s| s.bg(press))
        .child(crate::motion::glow(None, p.fill2, r))
        .child(
            canvas(move |b, _, _| seen.set(Some(b)), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
        .child(div().min_w(px(0.)).truncate().child(label))
        .child(icon("ChevronDown", true, p.mu))
        .on_click(move |e, window, cx| {
            let at = drawn.get().map_or(e.position(), |b| b.bottom_left());
            open(at, e.is_keyboard(), window, cx)
        })
        .into_any_element()
}

/// A list's search or filter: a loupe in a quiet fill.
pub fn search(input: &Entity<gpui_kit::component::input::InputState>, p: &Pal) -> Div {
    div()
        .flex_1()
        .min_w(px(0.))
        .h(z(crate::tokens::CTL))
        .pl(z(8.))
        .pr(z(4.))
        .flex()
        .items_center()
        .gap(z(6.))
        .rounded(crate::tokens::radius(crate::tokens::R2))
        .bg(p.fill)
        .child(icon("Search", true, p.fa))
        .child(
            div().flex_1().min_w(px(0.)).child(
                gpui_kit::component::input::Input::new(input)
                    .appearance(false)
                    .cleanable(true)
                    .px_0()
                    .text_size(z(13.)),
            ),
        )
}

/// A text area's quiet fill.
pub fn area(p: &Pal) -> Div {
    div()
        .min_h(z(58.))
        .px(z(2.))
        .py(z(4.))
        .rounded(crate::tokens::radius(crate::tokens::R2))
        .bg(p.fill)
        .text_size(z(13.))
}

/// `.seg`: the soft track the segmented buttons sit in.
pub fn seg(id: impl Into<SharedString>, p: &Pal) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .flex_none()
        .gap(cpx(2.))
        .p(z(2.))
        .rounded(crate::tokens::radius(crate::tokens::R2))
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
        .h(z(24.))
        .px(z(pad))
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::tokens::radius(crate::tokens::R1))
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
    let kind = match kind {
        Btn::Plain => crate::page::Btn::Plain,
        Btn::Pri => crate::page::Btn::Primary,
        Btn::Ghost => crate::page::Btn::Ghost,
        Btn::Danger => crate::page::Btn::Danger,
    };
    let id = ElementId::Name(id.into());
    crate::page::inked(id, label, None, kind, true, enabled, p.inks())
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
    let tip = label.clone();
    let id = ElementId::Name(id.into());
    crate::page::icon_inked(id, label, Some(name), 24., enabled, p.inks())
        .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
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
        .rounded(crate::tokens::r1())
        .cursor_pointer()
        .when(on, |d| d.bg(p.solid))
        .when(!on, |d| d.border(px(1.5)).border_color(p.tx.opacity(0.32)))
        .when(on, |d| {
            d.child(match crate::icons::named("Check", z(12.), p.on_solid) {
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

/// A quiet line where a list has nothing to show.
pub fn empty(text: impl Into<SharedString>, p: &Pal) -> Div {
    div()
        .w_full()
        .px(z(8.))
        .py(z(12.))
        .text_size(z(13.))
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

//! The parts pages share (`docs/ui-291`, section 7 of the mockup): the page (28px from the
//! top, `clamp(16px, 4cqw, 48px)` from the sides, left-aligned), its column ([`PAGE_WIDTH`],
//! 32px between blocks), the header (a 20px title, a quiet line under it, the buttons at its
//! right), section headings over a hairline, the buttons (28px, 32px in dialogs and pages) and
//! fields. One sheet and hairlines; colour only for state.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;
use crate::tokens::{
    radius, CTL, CTL_L, FILL, FILL2, R2, TEXT_BODY, TEXT_META, TEXT_PAGE, TEXT_UI,
};

/// A page's column, and one of rows with columns of their own.
pub const PAGE_WIDTH: f32 = 860.;
pub const PAGE_WIDE: f32 = 1760.;
/// Above and below a page's column, and between its blocks.
pub const PAGE_TOP: f32 = 28.;
pub const PAGE_END: f32 = 48.;
pub const PAGE_GAP: f32 = 32.;

/// CSS px that follow the app zoom.
pub fn z(v: f32) -> Rems {
    rems(v / 16.0)
}

/// The theme's colours under the names the stylesheets use.
#[derive(Clone, Copy)]
pub struct Pal {
    pub tx: Hsla,
    pub mu: Hsla,
    pub fa: Hsla,
    /// `--hair`: the hairline between rows.
    pub hair: Hsla,
    /// `--fill` / `--fill2`: a control's quiet fill, and on hover.
    pub fill: Hsla,
    pub fill2: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub err: Hsla,
    /// `--solid` / `--on-solid`: the primary button.
    pub solid: Hsla,
    pub solid_hover: Hsla,
    pub on_solid: Hsla,
    pub bg: Hsla,
    pub panel: Hsla,
    pub line: Hsla,
}

pub fn pal(cx: &App) -> Pal {
    let t = cx.theme();
    Pal {
        tx: t.foreground,
        mu: t.muted_foreground,
        fa: t.muted_foreground.opacity(0.72),
        hair: t.foreground.opacity(0.08),
        fill: t.foreground.opacity(0.06),
        fill2: t.foreground.opacity(0.105),
        ok: t.success,
        warn: t.warning,
        err: t.danger,
        solid: t.primary,
        solid_hover: t.primary_hover,
        on_solid: t.primary_foreground,
        bg: t.background,
        panel: t.popover,
        line: t.border,
    }
}

/// The widest a dialog may be: the window, less 12px at each side.
pub fn fit(window: &Window) -> Pixels {
    (window.viewport_size().width - crate::tokens::cpx(24.)).max(px(200.))
}

/// The raised card's edge and shadow (`.cm, .cp, .dlg, .mp-pop…` in parts.css): no border,
/// a 0.5px ring of `--edge` (text at 10%) and two soft shadows; the light themes get a 1px
/// ring and lighter shadows.
pub fn pop_shadow(cx: &App) -> Vec<BoxShadow> {
    let t = cx.theme();
    let dark = t.mode.is_dark();
    let shadow = |a: f32, y: f32, blur: f32, spread: f32| BoxShadow {
        color: hsla(0., 0., 0., a),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    };
    let edge = BoxShadow {
        color: t.foreground.opacity(0.10),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(if dark { 0.5 } else { 1. }),
        inset: false,
    };
    if dark {
        vec![edge, shadow(0.16, 4., 12., 0.), shadow(0.5, 24., 60., -14.)]
    } else {
        vec![
            edge,
            shadow(0.06, 3., 10., 0.),
            shadow(0.22, 24., 56., -16.),
        ]
    }
}

/// `color-mix(in srgb, var(--err) 82%, var(--tx))`: a danger button's words.
pub fn danger_text(p: Pal) -> Hsla {
    let (a, b) = (Rgba::from(p.err), Rgba::from(p.tx));
    let l = |x: f32, y: f32| x + (y - x) * 0.18;
    Hsla::from(Rgba {
        r: l(a.r, b.r),
        g: l(a.g, b.g),
        b: l(a.b, b.b),
        a: 1.,
    })
}

/// A page's side padding: `clamp(16px, 4cqw, 48px)` of its width.
pub fn side_pad(width: f32) -> f32 {
    (width * 0.04).clamp(16., 48.)
}

/// The page's width as last laid out (CSS px), for `cqw` sizes; read a frame late.
#[derive(Clone)]
pub struct PageWidth(Rc<Cell<f32>>);

impl Default for PageWidth {
    fn default() -> Self {
        PageWidth(Rc::new(Cell::new(1100.)))
    }
}

impl PageWidth {
    pub fn get(&self) -> f32 {
        self.0.get()
    }

    /// An invisible layer that keeps the width of the box it fills, and a new frame when the
    /// width crosses one of `breaks` (CSS px), so a layout chosen by width (`@container …
    /// (max-width: …)`) doesn't wait for the next one.
    pub fn measure_at(&self, breaks: &'static [f32]) -> impl IntoElement {
        let cell = self.0.clone();
        canvas(
            move |b, window, cx| {
                let zoom = f32::from(window.rem_size()) / 16.;
                let now = f32::from(b.size.width) / zoom.max(0.1);
                let was = cell.replace(now);
                if breaks.iter().any(|&w| (was <= w) != (now <= w)) {
                    redraw_soon(window, cx);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

/// Another frame right after this one, for a layout read from what this frame measured.
/// `window.refresh()` (and a notify) does nothing while a frame is being drawn, and a
/// next-frame callback may wait for the next input event (seen on X11), so this asks from a
/// task, once the frame is done.
pub fn redraw_soon(window: &Window, cx: &App) {
    window
        .spawn(cx, async move |cx| {
            let _ = cx.update(|window, _| window.refresh());
        })
        .detach();
}

/// A page with its column: scrolls, left-aligned, [`PAGE_WIDTH`] at most; drawn again when its
/// width crosses one of `breaks` (CSS px; see `measure_at`).
pub fn page_at(
    id: impl Into<ElementId>,
    width: &PageWidth,
    breaks: &'static [f32],
    cx: &App,
) -> (Stateful<Div>, Div) {
    let pad = side_pad(width.get());
    let outer = div()
        .id(id)
        .relative()
        .size_full()
        .overflow_y_scroll()
        .bg(cx.theme().background)
        // `body { line-height: 1.5 }`.
        .line_height(relative(1.5))
        .pt(z(PAGE_TOP))
        .px(z(pad))
        .pb(z(PAGE_END))
        .child(width.measure_at(breaks));
    let column = div()
        .w_full()
        .max_w(z(PAGE_WIDTH))
        .flex()
        .flex_col()
        .gap(z(PAGE_GAP));
    (outer, column)
}

/// `.pj-hd`: the title (with an icon before it), the line under it, and the buttons.
pub fn header(
    title: impl Into<SharedString>,
    icon: Option<AnyElement>,
    sub: Option<String>,
    actions: Vec<AnyElement>,
    cx: &App,
) -> Div {
    let p = pal(cx);
    div()
        .flex()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap(z(12.))
        .child(
            div()
                .flex_1()
                .min_w(z(220.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(z(10.))
                        .text_size(z(TEXT_PAGE))
                        .line_height(relative(1.3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.tx)
                        .children(icon)
                        .child(div().min_w(px(0.)).truncate().child(title.into())),
                )
                .when_some(sub, |d, s| {
                    d.child(
                        div()
                            .mt(z(2.))
                            .text_size(z(TEXT_UI))
                            .line_height(relative(1.5))
                            .text_color(p.fa)
                            .child(s),
                    )
                }),
        )
        .when(!actions.is_empty(), |d| {
            d.child(div().flex_none().flex().gap(z(8.)).children(actions))
        })
}

/// A section's heading, with its count when given.
pub fn heading(title: impl Into<SharedString>, count: Option<usize>, cx: &App) -> Div {
    let p = pal(cx);
    div()
        .flex()
        .items_baseline()
        .gap(z(8.))
        .text_size(z(TEXT_BODY))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.tx)
        .child(title.into())
        .when_some(count, |d, n| {
            d.child(
                div()
                    .text_size(z(TEXT_META))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(p.fa)
                    .child(n.to_string()),
            )
        })
}

/// A section's heading over a hairline, with a quiet note and a button at its end.
pub fn section_head(
    title: impl Into<SharedString>,
    note: Option<String>,
    action: Option<AnyElement>,
    cx: &App,
) -> Div {
    head_line(heading(title, None, cx), note, action, cx)
}

/// [`section_head`] with a count.
pub fn counted_head(title: impl Into<SharedString>, count: usize, cx: &App) -> Div {
    head_line(heading(title, Some(count), cx), None, None, cx)
}

/// A section's heading where there is little room (the page's side column, a narrow page): the
/// note goes under the hairline and wraps.
pub fn tight_head(
    title: impl Into<SharedString>,
    note: Option<String>,
    action: Option<AnyElement>,
    tight: bool,
    cx: &App,
) -> Div {
    if !tight {
        return section_head(title, note, action, cx);
    }
    div()
        .flex()
        .flex_col()
        .child(section_head(title, None, action, cx))
        .when_some(note, |d, n| {
            d.child(
                div()
                    .pt(z(8.))
                    .pb(z(4.))
                    .text_size(z(TEXT_META))
                    .line_height(relative(1.5))
                    .text_color(pal(cx).fa)
                    .child(n),
            )
        })
}

/// A list's row: `h` tall at least (times density), lit up under the pointer 8px past its
/// words, a hairline under them.
pub fn line(row: Stateful<Div>, h: f32, cx: &App) -> Stateful<Div> {
    let p = pal(cx);
    row.relative()
        .mx(z(-8.))
        .px(z(8.))
        .min_h(z(h * crate::theme::density(cx)))
        .flex()
        .items_center()
        .gap(z(12.))
        .text_size(z(TEXT_UI))
        .child(crate::motion::glow(None, p.fill, radius(R2)))
        .child(
            div()
                .absolute()
                .bottom_0()
                .left(z(8.))
                .right(z(8.))
                .h(px(1.))
                .bg(p.hair),
        )
}

/// Whether a section has little room; its page sets it before drawing it.
pub type Tight = Rc<Cell<bool>>;

fn head_line(title: Div, note: Option<String>, action: Option<AnyElement>, cx: &App) -> Div {
    let p = pal(cx);
    div()
        .min_h(z(36.))
        .flex()
        .items_center()
        .gap(z(10.))
        .border_b_1()
        .border_color(p.hair)
        .child(title.flex_none())
        .when_some(note, |d, n| {
            d.child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(z(TEXT_META))
                    .text_color(p.fa)
                    .child(n),
            )
        })
        .when_some(action, |d, a| d.child(div().ml_auto().flex_none().child(a)))
}

/// A `.btn`'s kind.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    /// `.btn`: a quiet fill.
    Plain,
    /// `.btn.pri`: solid, near-white on dark.
    Primary,
    /// `.btn.gh`: no fill until hovered.
    Ghost,
    /// `.btn.dng`: a tint of the error colour.
    Danger,
}

/// `.btn` (`.btn.sm` when `small`), with a small icon (`icons.tsx` name) before the words;
/// `enabled` false dims it (`:disabled`, 0.5) and takes no clicks.
pub fn btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<&str>,
    kind: Btn,
    small: bool,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    inked(id, label, icon, kind, small, enabled, inks(cx))
}

/// [`btn`] with its inks, for code that has no context at hand.
pub fn inked(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<&str>,
    kind: Btn,
    small: bool,
    enabled: bool,
    i: Inks,
) -> Stateful<Div> {
    let label = label.into();
    let (d, fg) = shape(id, kind, small, enabled, i);
    d.a11y_button(label.clone())
        .when_some(icon, |d, name| {
            d.children(
                crate::icons::named(name, z(14.), fg).map(|svg| lit_ink(svg, kind, enabled, i.tx)),
            )
        })
        .child(label)
}

/// What a button is drawn with.
#[derive(Clone, Copy)]
pub struct Inks {
    pub tx: Hsla,
    pub mu: Hsla,
    pub solid: Hsla,
    pub solid_hover: Hsla,
    pub on_solid: Hsla,
    pub danger: Hsla,
    /// Density, which the height follows.
    pub dens: f32,
}

pub fn inks(cx: &App) -> Inks {
    let p = pal(cx);
    Inks {
        tx: p.tx,
        mu: p.mu,
        solid: p.solid,
        solid_hover: p.solid_hover,
        on_solid: p.on_solid,
        danger: danger_text(p),
        dens: crate::theme::density(cx),
    }
}

/// The icon of a quiet button takes the words' colour with them.
fn lit_ink(icon: Svg, kind: Btn, enabled: bool, tx: Hsla) -> Svg {
    icon.when(enabled && kind == Btn::Ghost, |i| {
        i.group_hover(BTN, move |s| s.text_color(tx))
    })
}

/// The group a button's icon lights up with.
const BTN: &str = "btn";

/// A button without its words, for the caller to fill and name, and the ink its icon takes:
/// 28px, or 32px in dialogs and pages.
pub fn shape(
    id: impl Into<ElementId>,
    kind: Btn,
    small: bool,
    enabled: bool,
    i: Inks,
) -> (Stateful<Div>, Hsla) {
    let (quiet, lifted) = (i.tx.opacity(FILL), i.tx.opacity(FILL2));
    let (rest, lit, fg) = match kind {
        Btn::Plain => (Some(quiet), lifted, i.tx),
        Btn::Primary => (Some(i.solid), i.solid_hover, i.on_solid),
        Btn::Ghost => (None, quiet, i.mu),
        Btn::Danger => (Some(quiet), lifted, i.danger),
    };
    let r2 = radius(R2);
    let d = div()
        .id(id)
        .group(BTN)
        .flex_none()
        .min_h(z(if small { CTL } else { CTL_L } * i.dens))
        .px(z(if small { 11. } else { 14. }))
        .flex()
        .items_center()
        .justify_center()
        .gap(z(7.))
        .rounded(r2)
        .text_size(z(TEXT_UI))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .whitespace_nowrap()
        .when(enabled, |d| {
            d.cursor_pointer()
                .active(|s| s.opacity(0.8))
                .when(kind == Btn::Ghost, |d| d.hover(move |s| s.text_color(i.tx)))
                .child(crate::motion::glow(rest, lit, r2))
        })
        .when(!enabled, |d| {
            d.opacity(0.5).when_some(rest, |d, rest| d.bg(rest))
        });
    (d, fg)
}

/// `.icon-btn.sm`: a 24px square with an icon, filled on hover.
pub fn icon_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: &str,
    cx: &App,
) -> Stateful<Div> {
    icon_shape(id, label, Some(icon), 24., true, cx)
}

/// A `size`px square button: its icon is quiet, and lights up with the fill on hover. Without
/// an `icon` the caller adds its own.
pub fn icon_shape(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<&str>,
    size: f32,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    icon_inked(id, label, icon, size, enabled, inks(cx))
}

/// [`icon_shape`] with its inks.
pub fn icon_inked(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<&str>,
    size: f32,
    enabled: bool,
    p: Inks,
) -> Stateful<Div> {
    let r2 = radius(R2);
    let ink = icon.and_then(|i| {
        crate::icons::named(i, z(if size < 28. { 14. } else { 16. }), p.mu)
            .map(|i| lit_ink(i, Btn::Ghost, enabled, p.tx))
    });
    div()
        .id(id)
        .group(BTN)
        .a11y_button(label)
        .flex_none()
        .size(z(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(r2)
        .text_color(p.mu)
        .when(enabled, |d| {
            d.cursor_pointer()
                .active(|s| s.opacity(0.8))
                .hover(move |s| s.text_color(p.tx))
                .child(crate::motion::glow(None, p.tx.opacity(FILL2), r2))
        })
        .when(!enabled, |d| d.opacity(0.45))
        .children(ink)
}

/// A one-line input in the fields' look: the quiet fill, a ring only while it has the keyboard.
pub fn soft(input: Input, cx: &App) -> Input {
    let p = pal(cx);
    input
        .h(z(CTL_L * crate::theme::density(cx)))
        .px(z(10.))
        .bg(p.fill)
        .border_color(transparent_black())
        .rounded(radius(R2))
        .text_size(z(TEXT_UI))
}

/// `.inpt` (`.inpt.mono` when `mono`): the field's quiet fill, no border.
pub fn field(state: &Entity<InputState>, mono: bool, invalid: bool, cx: &App) -> Div {
    let p = pal(cx);
    let dens = crate::theme::density(cx);
    div()
        .w_full()
        .min_w(px(0.))
        .h(z(CTL_L * dens))
        .px(z(10.))
        .flex()
        .items_center()
        .rounded(radius(R2))
        .bg(p.fill)
        .when(invalid, |d| d.border_1().border_color(p.err))
        .font_family(if mono {
            crate::fonts::mono()
        } else {
            crate::fonts::ui()
        })
        .text_size(z(TEXT_UI))
        .child(
            div().flex_1().min_w(px(0.)).child(
                Input::new(state)
                    .appearance(false)
                    .px_0()
                    .text_size(z(TEXT_UI)),
            ),
        )
}

/// `.team-f`: a field's label (with its quiet note, `em`) over the field.
pub fn labeled(label: &str, note: Option<String>, field: impl IntoElement, cx: &App) -> Div {
    let p = pal(cx);
    div()
        .min_w(px(0.))
        .flex()
        .flex_col()
        .gap(z(6.))
        .child(
            div()
                .flex()
                .items_baseline()
                .text_size(z(TEXT_META))
                .text_color(p.mu)
                .child(label.to_string())
                .when_some(note, |d, n| {
                    d.child(div().ml(z(6.)).text_color(p.fa).child(n))
                }),
        )
        .child(field)
}

/// `.pj-empty`: a quiet title and a line, left-aligned.
pub fn empty(title: &str, line: &str, cx: &App) -> Div {
    let p = pal(cx);
    div()
        .py(z(4.))
        .flex()
        .flex_col()
        .child(
            div()
                .mb(z(2.))
                .text_size(z(TEXT_UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.tx)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(z(13.))
                .text_color(p.fa)
                .child(line.to_string()),
        )
}

/// A checkbox's box: 16px, the accent with a check when on.
pub fn check_mark(on: bool, cx: &App) -> Div {
    let p = pal(cx);
    div()
        .size(z(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::tokens::r1())
        .map(|d| {
            if on {
                d.bg(crate::theme::accent(cx)).children(crate::icons::named(
                    "Check",
                    z(12.),
                    white(),
                ))
            } else {
                d.border_1().border_color(p.tx.opacity(0.28))
            }
        })
}

/// `.pn-spin`: a small ring turning, for a chat that works: a faint `--ok` track (30%) with
/// its top quarter in `--ok`, a turn every 0.8s.
pub fn spinner(id: impl Into<ElementId>, size: f32, ok: Hsla) -> AnyElement {
    ring(id, size, ok.opacity(0.3), ok, 800)
}

/// `.pn-spin.bg` (#39): work left running in the background; the same ring, quieter (22% /
/// 70%) and slower (2.4s), so it reads "still going".
pub fn spinner_bg(id: impl Into<ElementId>, size: f32, ok: Hsla) -> AnyElement {
    ring(id, size, ok.opacity(0.22), ok.opacity(0.7), 2400)
}

/// A `size` px circle with a 1.6px border in `track`, its top border in `top` (a quarter,
/// cut at the corners' diagonals as CSS draws it), turning once per `ms`; still with motion
/// off.
pub fn ring(id: impl Into<ElementId>, size: f32, track: Hsla, top: Hsla, ms: u64) -> AnyElement {
    // In the icons' 16-unit box at `size` px: the border's middle and its width.
    let unit = 16. / size;
    let r = (size - 1.6) / 2. * unit;
    let w = 1.6 * unit;
    let d = r * std::f32::consts::FRAC_1_SQRT_2;
    let circle = format!(r#"<circle cx="8" cy="8" r="{r:.3}" stroke-width="{w:.3}" />"#);
    let arc = format!(
        r#"<path d="M{:.3} {:.3}A{r:.3} {r:.3} 0 0 1 {:.3} {:.3}" stroke-width="{w:.3}" stroke-linecap="butt" />"#,
        8. - d,
        8. - d,
        8. + d,
        8. - d
    );
    div()
        .relative()
        .flex_none()
        .size(z(size))
        .child(
            crate::icons::stroke(&circle, z(size), track)
                .absolute()
                .top_0()
                .left_0(),
        )
        .child(crate::motion::looping(
            crate::icons::stroke(&arc, z(size), top)
                .absolute()
                .top_0()
                .left_0(),
            id,
            ms,
            0.,
            |t| t,
            |svg, t| {
                svg.with_transformation(Transformation::rotate(radians(t * std::f32::consts::TAU)))
            },
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::side_pad;

    #[test]
    fn side_padding_is_clamped_like_the_css() {
        assert_eq!(side_pad(300.), 16.);
        assert!((side_pad(1100.) - 44.).abs() < 0.01);
        assert_eq!(side_pad(3000.), 48.);
    }
}

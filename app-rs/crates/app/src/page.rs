//! The React app's page parts, as its stylesheets end up drawing them (`parts.css` over
//! `refresh.css` over `ui.css`): the page (`.page`, 30px from the top, `clamp(22px, 3.6cqw,
//! 48px)` from the sides, left-aligned), its column (`.pj`/`.page-in`, 760px, 30px between
//! blocks), the header (`.pj-hd`: a 22px title, a quiet line under it, the buttons at its
//! right), section headings (`.pj-h`, 13.5px semibold in the text colour), the buttons
//! (`.btn`, `.btn.pri`, `.btn.gh`, `.btn.dng`, `.btn.sm`) and fields (`.inpt`). One sheet
//! and hairlines; colour only for state.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;

/// `--page-width` (`.pj`, `.page-in`).
pub const PAGE_WIDTH: f32 = 760.;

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

/// `.page`'s side padding: `clamp(22px, 3.6cqw, 48px)` of the page's width.
pub fn side_pad(width: f32) -> f32 {
    (width * 0.036).clamp(22., 48.)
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

/// `.page` with its `.pj` column: scrolls, left-aligned, 760px wide at most.
pub fn page(id: impl Into<ElementId>, width: &PageWidth, cx: &App) -> (Stateful<Div>, Div) {
    page_at(id, width, &[], cx)
}

/// `page`, drawn again when its width crosses one of `breaks` (CSS px; see `measure_at`).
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
        .pt(z(30.))
        .px(z(pad))
        .pb(z(64.))
        .child(width.measure_at(breaks));
    let column = div()
        .w_full()
        .max_w(z(PAGE_WIDTH))
        .flex()
        .flex_col()
        .gap(z(30.));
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
        .gap(z(24.))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(z(10.))
                        .text_size(z(22.))
                        .line_height(relative(1.25))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.tx)
                        .children(icon)
                        .child(div().min_w(px(0.)).truncate().child(title.into())),
                )
                .when_some(sub, |d, s| {
                    d.child(
                        div()
                            .mt(z(4.))
                            .text_size(z(13.5))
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

/// `.pj-h`: a section's heading, with its count (`.sch-n`) when given.
pub fn heading(title: impl Into<SharedString>, count: Option<usize>, cx: &App) -> Div {
    let p = pal(cx);
    div()
        .flex()
        .items_baseline()
        .text_size(z(13.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(p.tx)
        .child(title.into())
        .when_some(count, |d, n| {
            d.child(
                // A space, then `.sch-n`'s 4px.
                div()
                    .ml(z(7.5))
                    .text_size(z(11.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(p.fa)
                    .child(n.to_string()),
            )
        })
}

/// `.team-hd`: a section's heading, its quiet note (`.team-n`), and a button at its end.
pub fn section_head(
    title: impl Into<SharedString>,
    note: Option<String>,
    action: Option<AnyElement>,
    cx: &App,
) -> Div {
    let p = pal(cx);
    div()
        .min_h(z(32.))
        .mb(z(6.))
        .flex()
        .items_center()
        .gap(z(10.))
        .child(heading(title, None, cx).flex_none())
        .when_some(note, |d, n| {
            d.child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(z(11.))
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
    let p = pal(cx);
    let dens = crate::theme::density(cx);
    let label = label.into();
    let (bg, fg) = match kind {
        Btn::Plain => (p.fill, p.tx),
        Btn::Primary => (p.solid, p.on_solid),
        Btn::Ghost => (transparent_black(), p.mu),
        Btn::Danger => (p.err.opacity(0.14), danger_text(p)),
    };
    div()
        .id(id)
        .a11y_button(label.clone())
        .flex_none()
        .min_h(z(32. * dens))
        .px(z(if small { 9. } else { 13. }))
        .flex()
        .items_center()
        .justify_center()
        .gap(z(if small { 6. } else { 8. }))
        .rounded(z(8.))
        .bg(bg)
        .text_size(z(if small { 12. } else { 13. }))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .whitespace_nowrap()
        .when(enabled, |d| {
            d.cursor_pointer().hover(move |s| match kind {
                Btn::Plain => s.bg(p.fill2),
                Btn::Primary => s.bg(p.solid_hover),
                Btn::Ghost => s.bg(p.fill).text_color(p.tx),
                Btn::Danger => s.bg(p.err.opacity(0.22)),
            })
        })
        .when(!enabled, |d| d.opacity(0.5))
        .when_some(icon, |d, name| {
            d.children(crate::icons::react(name, z(14.), fg))
        })
        .child(label)
}

/// `.icon-btn.sm`: a 24px square with an icon, filled on hover.
pub fn icon_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: &str,
    cx: &App,
) -> Stateful<Div> {
    let p = pal(cx);
    div()
        .id(id)
        .a11y_button(label)
        .flex_none()
        .size(z(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(z(8.))
        .cursor_pointer()
        .text_color(p.mu)
        .hover(move |s| s.bg(p.fill2).text_color(p.tx))
        .children(crate::icons::react(icon, z(14.), p.mu))
}

/// `.inpt` (`.inpt.mono` when `mono`): the field's quiet fill, no border.
pub fn field(state: &Entity<InputState>, mono: bool, invalid: bool, cx: &App) -> Div {
    let p = pal(cx);
    let dens = crate::theme::density(cx);
    div()
        .w_full()
        .min_w(px(0.))
        .h(z(34. * dens))
        .px(z(10.))
        .flex()
        .items_center()
        .rounded(z(8.))
        .bg(p.fill)
        .when(invalid, |d| d.border_1().border_color(p.err))
        .font_family(if mono {
            crate::fonts::MONO
        } else {
            crate::fonts::UI
        })
        .text_size(z(if mono { 12.5 } else { 13.5 }))
        .child(
            div().flex_1().min_w(px(0.)).child(
                Input::new(state)
                    .appearance(false)
                    .px_0()
                    .text_size(z(if mono { 12.5 } else { 13.5 })),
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
                .text_size(z(11.5))
                .text_color(p.fa)
                .child(label.to_string())
                .when_some(note, |d, n| {
                    d.child(div().ml(z(4.)).text_size(z(11.)).child(n))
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
                .text_size(z(14.))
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

/// A name's first letter in a quiet circle (`Initial`).
pub fn initial(name: &str, size: f32, cx: &App) -> Div {
    let t = cx.theme();
    let letter = name
        .trim()
        .chars()
        .next()
        .map_or("?".to_string(), |c| c.to_uppercase().to_string());
    div()
        .size(z(size))
        .flex_none()
        .rounded_full()
        .bg(t.muted)
        .border_1()
        .border_color(t.border)
        .flex()
        .items_center()
        .justify_center()
        .text_size(z((size * 0.48).round()))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.muted_foreground)
        .child(letter)
}

/// `AccountAvatar`: the letter with the CLI's mark on its corner.
pub fn account_avatar(cli: &str, name: &str, size: f32, cx: &App) -> Div {
    div()
        .relative()
        .flex_none()
        .child(initial(name, size, cx))
        .child(
            div()
                .absolute()
                .right(z(-3.))
                .bottom(z(-3.))
                .child(crate::shell::provider_mark(cli, name, 12., cx)),
        )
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
        assert_eq!(side_pad(300.), 22.);
        assert!((side_pad(1100.) - 39.6).abs() < 0.01);
        assert_eq!(side_pad(3000.), 48.);
    }
}

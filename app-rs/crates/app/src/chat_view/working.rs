//! The working line (`chat-working`, chat.css): the chat's own provider logo popping and
//! turning (`ui-icon-pop`), "Working" / "Thinking" with a light passing over it
//! (`chat-shimmer`), and the time once it is past two seconds. Also the small line
//! icons the chat draws.

use crate::tokens::cpx;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use wraithgrid_i18n::t;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::{now_ms, ChatItem};

use super::transcript::TEXT_QUIET_MS;
use super::ChatView;

/// The line icons the chat draws (`icons_svg.rs`).
#[derive(Clone, Copy)]
pub enum Icon {
    Folder,
    Branch,
    File,
    Commit,
    Quote,
}

impl Icon {
    fn name(self) -> &'static str {
        match self {
            Icon::Folder => "Folder",
            Icon::Branch => "Branch",
            Icon::File => "File",
            Icon::Commit => "Commit",
            Icon::Quote => "Quote",
        }
    }
}

thread_local! {
    static IMAGES: RefCell<HashMap<String, Arc<Image>>> = RefCell::new(HashMap::new());
}

/// One SVG as an image, made once per text.
fn svg_image(svg: String) -> Arc<Image> {
    IMAGES.with(|m| {
        m.borrow_mut()
            .entry(svg.clone())
            .or_insert_with(|| Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))
            .clone()
    })
}

fn hex(c: Hsla) -> (String, f32) {
    let c = Rgba::from(c);
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    (format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b)), c.a)
}

/// The icon at `size` px in `color`.
pub fn icon(i: Icon, size: f32, color: Hsla) -> Svg {
    crate::icons::named_or_blank(i.name(), cpx(size), color)
}

/// Offline provider marks (`provider-logos.json`): body and view box size.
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

/// Frames of one turn of the pop.
pub(crate) const FRAMES: usize = 40;
const POP: Duration = Duration::from_millis(1600);

/// `ui-icon-pop` at `t` (0..1): scale and turn (degrees). Up to 1.2 and 45° at 40%, back to
/// its size by 60%, and turned back by the end, eased in and out.
pub fn pop_at(t: f32) -> (f32, f32) {
    let ease = |x: f32| x * x * (3. - 2. * x);
    let t = t.rem_euclid(1.);
    if t < 0.4 {
        let k = ease(t / 0.4);
        (1. + 0.2 * k, 45. * k)
    } else if t < 0.6 {
        let k = ease((t - 0.4) / 0.2);
        (1.2 - 0.2 * k, 45.)
    } else {
        let k = ease((t - 0.6) / 0.4);
        (1., 45. * (1. - k))
    }
}

/// An SVG `body` (a `w`×`h` view box) at one frame of its pop, declared `size` px wide: its
/// parts turn about the centre inside a box a half larger, so the corners never clip. Also
/// the sidebar's working icons (`shell/sidebar.rs`).
pub(crate) fn pop_svg(body: &str, w: f64, h: f64, frame: usize, size: f32) -> String {
    let (scale, turn) = pop_at(frame as f32 / FRAMES as f32);
    let (pw, ph) = (w * 0.25, h * 0.25);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{size:.0}" height="{size:.0}" viewBox="{} {} {} {}"><g transform="translate({} {}) rotate({turn:.2}) scale({scale:.3}) translate({} {})">{}</g></svg>"#,
        -pw,
        -ph,
        w * 1.5,
        h * 1.5,
        w / 2.,
        h / 2.,
        -w / 2.,
        -h / 2.,
        body
    )
}

/// The logo at one frame of its pop; the row keeps its 15px place.
fn logo_frame(cli: &str, color: Hsla, frame: usize) -> Option<Arc<Image>> {
    let (body, w, h) = provider_logos().get(cli)?;
    let (c, _) = hex(color);
    let body = body.replace("currentColor", &c);
    Some(svg_image(pop_svg(&body, *w, *h, frame, 96.)))
}

/// The working logo, popping and turning; a CLI without a mark: its initial, still.
pub(super) fn working_logo(cli: &str, name: &str, id: SharedString, cx: &App) -> AnyElement {
    let color = cx.theme().foreground;
    if logo_frame(cli, color, 0).is_none() {
        return crate::shell::provider_mark(cli, name, 15., cx);
    }
    let cli = cli.to_string();
    crate::motion::looping(
        div().relative().flex_none().size(cpx(15.)),
        id,
        POP.as_millis() as u64,
        0.,
        |t| t,
        move |d, t| {
            let frame = ((t * FRAMES as f32) as usize).min(FRAMES - 1);
            d.when_some(logo_frame(&cli, color, frame), |d, image| {
                d.child(
                    img(image)
                        .absolute()
                        .left(cpx(-3.75))
                        .top(cpx(-3.75))
                        .size(cpx(22.5)),
                )
            })
        },
    )
}

/// How bright each character is under the passing light at `t` (0..1): a band about a fifth of
/// the word wide crossing it left to right, with a pause off its end.
pub fn shimmer_at(n: usize, t: f32) -> Vec<f32> {
    let center = -0.6 + 2.2 * t;
    (0..n)
        .map(|i| {
            let p = (i as f32 + 0.5) / n.max(1) as f32;
            (1. - (p - center).abs() / 0.22).clamp(0., 1.)
        })
        .collect()
}

fn mix(a: Hsla, b: Hsla, k: f32) -> Hsla {
    let (a, b) = (Rgba::from(a), Rgba::from(b));
    let l = |x: f32, y: f32| x + (y - x) * k;
    Hsla::from(Rgba {
        r: l(a.r, b.r),
        g: l(a.g, b.g),
        b: l(a.b, b.b),
        a: l(a.a, b.a),
    })
}

/// "Working" with the light passing over it (`cw-label`).
pub(super) fn shimmer_label(label: &'static str, id: SharedString, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (dim, lit) = (theme.muted_foreground, theme.foreground);
    crate::motion::looping(
        div(),
        id,
        2200,
        1.,
        |t| t,
        move |d, t| {
            let glow = shimmer_at(label.chars().count(), t);
            let mut at = 0;
            let runs = label.chars().zip(glow).map(|(c, k)| {
                let r = at..at + c.len_utf8();
                at = r.end;
                (
                    r,
                    HighlightStyle {
                        color: Some(mix(dim, lit, k)),
                        ..Default::default()
                    },
                )
            });
            d.child(StyledText::new(label).with_highlights(runs.collect::<Vec<_>>()))
        },
    )
}

impl ChatView {
    /// The working line shows: a turn runs, nothing waits on you, and no answer is streaming
    /// in (one that has been still a moment lets it back, #129).
    pub(super) fn working_shown(&self) -> bool {
        if !self.thread.busy || self.thread.pending_approval().is_some() {
            return false;
        }
        let last = self.thread.items.last();
        !(matches!(last, Some(ChatItem::Assistant { .. }))
            && now_ms() - self.x.text_at < TEXT_QUIET_MS)
    }

    /// "Thinking" / "Working" under the last row while a turn runs, with its time
    /// (`chat-working`).
    pub(super) fn working_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.working_shown() {
            return None;
        }
        let name = self
            .current_choice()
            .map_or_else(|| self.setup.cli.clone(), |a| a.name.clone());
        Some(working_row(
            &self.pane_id,
            &self.thread,
            (&self.setup.cli, &name),
            cx,
        ))
    }
}

/// The working line of a thread that runs (`chat-working`): the CLI's logo popping, "Working"
/// after a step or text, else "Thinking", and the turn's time from two seconds. Drawn by the
/// chat and its side chat (#239); `key` keeps their animations apart.
pub(super) fn working_row(
    key: &str,
    thread: &wraithgrid_chat::ChatThread,
    (cli, name): (&str, &str),
    cx: &App,
) -> AnyElement {
    let label = match thread.items.last() {
        Some(ChatItem::Tool(_) | ChatItem::Assistant { .. }) => t!("Working"),
        _ => t!("Thinking"),
    };
    let elapsed = thread.turn_started_at.map_or(0, |t| now_ms() - t);
    let logo = working_logo(cli, name, SharedString::from(format!("cw-logo-{key}")), cx);
    div()
        .id(SharedString::from(format!("working-{key}")))
        .role(Role::Status)
        .aria_label(label)
        .relative()
        .min_h(cpx(26.))
        .flex()
        .items_center()
        .gap(cpx(9.))
        .text_size(cpx(13.))
        .child(logo)
        .child(shimmer_label(
            label,
            SharedString::from(format!("cw-label-{key}")),
            cx,
        ))
        .when(elapsed >= 2000, |d| {
            d.child(
                div()
                    .text_size(cpx(12.))
                    .text_color(crate::theme::faint(cx))
                    .child(wraithgrid_chat::present::format_duration(elapsed as f64)),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` has a `test` of its own.
    use core::prelude::v1::test;

    #[test]
    fn the_pop_grows_turns_and_comes_back() {
        assert_eq!(pop_at(0.), (1., 0.));
        let (s, r) = pop_at(0.4);
        assert!((s - 1.2).abs() < 1e-4 && (r - 45.).abs() < 1e-4);
        let (s, r) = pop_at(0.6);
        assert!((s - 1.).abs() < 1e-4 && (r - 45.).abs() < 1e-4);
        let (s, r) = pop_at(0.9999);
        assert!((s - 1.).abs() < 1e-4 && r < 0.1);
    }

    #[test]
    fn the_light_crosses_the_word() {
        let start = shimmer_at(7, 0.);
        assert!(start.iter().all(|k| *k == 0.));
        let mid = shimmer_at(7, 0.5);
        assert!(mid[3] > 0.9 && mid[0] < 0.1);
        assert!(shimmer_at(7, 0.95).iter().all(|k| *k == 0.));
    }

    #[test]
    fn every_logo_frame_is_an_svg() {
        for frame in [0, 10, FRAMES - 1] {
            assert!(logo_frame("claude", gpui_kit::black(), frame).is_some());
        }
        assert!(logo_frame("nope", gpui_kit::black(), 0).is_none());
    }
}

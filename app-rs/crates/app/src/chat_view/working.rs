//! The working line (`chat-working`, chat.css): the chat's own provider logo popping and
//! turning (`ui-icon-pop`), "Working" / "Thinking" with a light passing over it
//! (`chat-shimmer`), and the time once it is past two seconds. At the end of a run it is the
//! run's last node: the timeline's line comes down into the logo. Also the small line icons
//! the chat draws (`icons.tsx`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::{now_ms, ChatItem};

use super::transcript::TEXT_QUIET_MS;
use super::ChatView;

/// The line icons (`icons.tsx`): a 16-unit view box, drawn with a 1.6 stroke.
#[derive(Clone, Copy)]
pub enum Icon {
    Folder,
    Branch,
    File,
    Commit,
    Quote,
}

impl Icon {
    fn body(self) -> &'static str {
        match self {
            Icon::Folder => {
                r#"<path d="M2 4.5A1.5 1.5 0 0 1 3.5 3H6l1.5 1.5h5A1.5 1.5 0 0 1 14 6v5.5A1.5 1.5 0 0 1 12.5 13h-9A1.5 1.5 0 0 1 2 11.5z"/>"#
            }
            Icon::Branch => {
                r#"<circle cx="5" cy="3.5" r="1.5"/><circle cx="5" cy="12.5" r="1.5"/><circle cx="11" cy="5" r="1.5"/><path d="M5 5v6M11 6.5c0 2.5-2 3.5-6 4"/>"#
            }
            Icon::File => r#"<path d="M4 2.5h5l3 3v8H4z"/><path d="M9 2.5v3h3"/>"#,
            Icon::Commit => r#"<circle cx="8" cy="8" r="2.5"/><path d="M8 1.5v4M8 10.5v4"/>"#,
            Icon::Quote => {
                r#"<path d="M3.5 8.5h3v3.5h-3zM3.5 8.5c0-2 .8-3.3 2.5-4M9.5 8.5h3v3.5h-3zM9.5 8.5c0-2 .8-3.3 2.5-4"/>"#
            }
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
pub fn icon(i: Icon, size: f32, color: Hsla) -> Img {
    let (c, a) = hex(color);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 16 16" fill="none" stroke="{c}" stroke-opacity="{a:.3}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
        i.body()
    );
    img(svg_image(svg)).size(px(size)).flex_none()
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
const FRAMES: usize = 40;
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

/// The logo at one frame of its pop: its parts turn inside a box a half larger, so the
/// corners never clip; the row keeps its 15px place.
fn logo_frame(cli: &str, color: Hsla, frame: usize) -> Option<Arc<Image>> {
    let (body, w, h) = provider_logos().get(cli)?;
    let (scale, turn) = pop_at(frame as f32 / FRAMES as f32);
    let (c, _) = hex(color);
    let (pw, ph) = (w * 0.25, h * 0.25);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="96" height="96" viewBox="{} {} {} {}"><g transform="translate({} {}) rotate({turn:.2}) scale({scale:.3}) translate({} {})">{}</g></svg>"#,
        -pw,
        -ph,
        w * 1.5,
        h * 1.5,
        w / 2.,
        h / 2.,
        -w / 2.,
        -h / 2.,
        body.replace("currentColor", &c)
    );
    Some(svg_image(svg))
}

/// The working logo, popping and turning; a CLI without a mark: its initial, still.
fn working_logo(cli: &str, name: &str, id: SharedString, cx: &App) -> AnyElement {
    let color = cx.theme().foreground;
    if logo_frame(cli, color, 0).is_none() {
        return crate::shell::provider_mark(cli, name, 15., cx);
    }
    let cli = cli.to_string();
    div()
        .relative()
        .flex_none()
        .size(px(15.))
        .with_animation(id, Animation::new(POP).repeat(), move |d, t| {
            let frame = ((t * FRAMES as f32) as usize).min(FRAMES - 1);
            d.when_some(logo_frame(&cli, color, frame), |d, image| {
                d.child(
                    img(image)
                        .absolute()
                        .left(px(-3.75))
                        .top(px(-3.75))
                        .size(px(22.5)),
                )
            })
        })
        .into_any_element()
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
fn shimmer_label(label: &'static str, id: SharedString, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (dim, lit) = (theme.muted_foreground, theme.foreground);
    div()
        .with_animation(
            id,
            Animation::new(Duration::from_millis(2200)).repeat(),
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
        .into_any_element()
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
    /// (`chat-working`). `tip`: the last row is a run's; the line runs into the logo.
    pub(super) fn working_line(&self, tip: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.working_shown() {
            return None;
        }
        let last = self.thread.items.last();
        let now = now_ms();
        let label = match last {
            Some(ChatItem::Tool(_) | ChatItem::Assistant { .. }) => "Working",
            _ => "Thinking",
        };
        let elapsed = self.thread.turn_started_at.map_or(0, |t| now - t);
        let theme = cx.theme().clone();
        let name = self
            .current_choice()
            .map_or_else(|| self.setup.cli.clone(), |a| a.name.clone());
        let logo = working_logo(
            &self.setup.cli,
            &name,
            SharedString::from(format!("cw-logo-{}", self.pane_id)),
            cx,
        );
        Some(
            div()
                .id(SharedString::from(format!("working-{}", self.pane_id)))
                .role(Role::Status)
                .aria_label(label)
                .relative()
                .py(px(6.))
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(12.5))
                .when(tip, |d| {
                    // The run's line comes down into the logo (`sp-tip`).
                    d.mt(px(-6.)).pl(px(4.5)).child(
                        div()
                            .absolute()
                            .left(px(11.5))
                            .top_0()
                            .h(px(13.5))
                            .w(px(1.))
                            .bg(theme.input),
                    )
                })
                .child(logo)
                .child(shimmer_label(
                    label,
                    SharedString::from(format!("cw-label-{}", self.pane_id)),
                    cx,
                ))
                .when(elapsed >= 2000, |d| {
                    d.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme.muted_foreground)
                            .child(wraithgrid_chat::present::format_duration(elapsed as f64)),
                    )
                })
                .into_any_element(),
        )
    }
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

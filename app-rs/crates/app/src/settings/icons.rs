//! The settings nav's and the account menu's stroke icons (`icons.tsx`, 16×16 at 1.6 stroke),
//! drawn as SVG images in any colour, made once per colour.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum PageIcon {
    User,
    Settings,
    Sun,
    Bell,
    Keyboard,
    Users,
    Chat,
    Gauge,
    Mods,
    Tool,
    Terminal,
    Branch,
    Globe,
    Monitor,
    Data,
    Info,
    Search,
    Feedback,
    Login,
    Chevron,
    Check,
}

impl PageIcon {
    fn body(self) -> &'static str {
        match self {
            PageIcon::User => {
                r#"<circle cx="8" cy="5.5" r="2.6"/><path d="M3 13.5c.6-2.7 2.5-4 5-4s4.4 1.3 5 4"/>"#
            }
            PageIcon::Settings => {
                r#"<path d="M2.5 4.5h11M2.5 8h11M2.5 11.5h11"/><circle cx="5.5" cy="4.5" r="1.5" fill="{bg}"/><circle cx="10.5" cy="8" r="1.5" fill="{bg}"/><circle cx="6.5" cy="11.5" r="1.5" fill="{bg}"/>"#
            }
            PageIcon::Sun => {
                r#"<circle cx="8" cy="8" r="3"/><path d="M8 1.5v1.5M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1 1M11.6 11.6l1 1M3.4 12.6l1-1M11.6 4.4l1-1"/>"#
            }
            PageIcon::Bell => r#"<path d="M4 11V7a4 4 0 0 1 8 0v4l1 1.5H3zM6.8 14.2h2.4"/>"#,
            PageIcon::Keyboard => {
                r#"<rect x="1.5" y="4" width="13" height="8" rx="1.5"/><path d="M4 7h1M7 7h1M10 7h2M4.5 9.5h7"/>"#
            }
            PageIcon::Users => {
                r#"<circle cx="6" cy="5.5" r="2.3"/><path d="M1.8 13c.4-2.3 2.1-3.6 4.2-3.6s3.8 1.3 4.2 3.6M10.5 3.4a2.2 2.2 0 0 1 0 4.2M12 9.6c1.3.5 2 1.6 2.2 3.4"/>"#
            }
            PageIcon::Chat => {
                r#"<path d="M3 4.5A1.5 1.5 0 0 1 4.5 3h7A1.5 1.5 0 0 1 13 4.5v5a1.5 1.5 0 0 1-1.5 1.5H7l-3 2.5V11h.5"/>"#
            }
            PageIcon::Gauge => {
                r#"<path d="M2.8 11.5a5.5 5.5 0 1 1 10.4 0"/><path d="M8 9.2l2.6-2.6"/>"#
            }
            PageIcon::Mods => r#"<path d="M6 2v3M10 2v3M4.5 5h7v2.5a3.5 3.5 0 0 1-7 0zM8 11v3"/>"#,
            PageIcon::Tool => {
                r#"<path d="M10.5 2.8a3 3 0 0 0-3.4 4L3 10.9 5.1 13l4.1-4.1a3 3 0 0 0 4-3.4l-1.8 1.8-1.7-.4-.4-1.7z"/>"#
            }
            PageIcon::Terminal => {
                r#"<rect x="2" y="3" width="12" height="10" rx="1.5"/><path d="M5 6.5l2 1.5-2 1.5M8.5 10H11"/>"#
            }
            PageIcon::Branch => {
                r#"<circle cx="5" cy="3.5" r="1.5"/><circle cx="5" cy="12.5" r="1.5"/><circle cx="11" cy="5" r="1.5"/><path d="M5 5v6M11 6.5c0 2.5-2 3.5-6 4"/>"#
            }
            PageIcon::Globe => {
                r#"<circle cx="8" cy="8" r="5.5"/><path d="M2.5 8h11M8 2.5c1.6 1.6 2.3 3.4 2.3 5.5S9.6 11.9 8 13.5C6.4 11.9 5.7 10.1 5.7 8S6.4 4.1 8 2.5z"/>"#
            }
            PageIcon::Monitor => {
                r#"<rect x="2" y="2.5" width="12" height="8.5" rx="1.5"/><path d="M6 13.5h4M8 11v2.5"/>"#
            }
            PageIcon::Data => {
                r#"<ellipse cx="8" cy="4" rx="5" ry="1.8"/><path d="M3 4v8c0 1 2.2 1.8 5 1.8s5-.8 5-1.8V4M3 8c0 1 2.2 1.8 5 1.8S13 9 13 8"/>"#
            }
            PageIcon::Info => r#"<circle cx="8" cy="8" r="5.5"/><path d="M8 7.2v3.6M8 5.2v.1"/>"#,
            PageIcon::Search => r#"<circle cx="7" cy="7" r="4"/><path d="M10 10l3.5 3.5"/>"#,
            PageIcon::Feedback => {
                r#"<path d="M3 4.5A1.5 1.5 0 0 1 4.5 3h7A1.5 1.5 0 0 1 13 4.5v5a1.5 1.5 0 0 1-1.5 1.5H7.5l-3 2.5V11A1.5 1.5 0 0 1 3 9.5z"/><path d="M8 5v2.5M8 9v.1"/>"#
            }
            PageIcon::Login => r#"<path d="M9 3h3.5v10H9M3 8h7M7.5 5.5L10 8l-2.5 2.5"/>"#,
            PageIcon::Chevron => r#"<path d="M4.5 6.5L8 10l3.5-3.5"/>"#,
            PageIcon::Check => r#"<path d="M3.5 8.5l3 3 6-7"/>"#,
        }
    }
}

thread_local! {
    static IMAGES: RefCell<HashMap<String, Arc<Image>>> = RefCell::new(HashMap::new());
}

fn hex(c: Hsla) -> (String, f32) {
    let c = Rgba::from(c);
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    (format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b)), c.a)
}

/// The icon at `size` CSS px (following the app zoom) in `color`; `bg` fills its knobs.
pub(crate) fn icon(i: PageIcon, size: f32, color: Hsla, bg: Hsla) -> Img {
    let (c, a) = hex(color);
    let (bg, _) = hex(bg);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 16 16" fill="none" stroke="{c}" stroke-opacity="{a:.3}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
        i.body().replace("{bg}", &bg)
    );
    let image = IMAGES.with(|m| {
        m.borrow_mut()
            .entry(svg.clone())
            .or_insert_with(|| Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes())))
            .clone()
    });
    img(image).size(rems(size / 16.0)).flex_none()
}

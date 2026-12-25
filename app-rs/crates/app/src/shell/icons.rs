//! The window's icons by name (`icons_svg.rs`, the one set), in any colour; shared by the
//! rail, the list, the top row, pane headers and menus.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::*;

/// CSS px that follow the app zoom.
pub(super) fn z(v: f32) -> Rems {
    rems(v / 16.0)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Glyph {
    Plus,
    Close,
    Minimize,
    Maximize,
    Compose,
    Search,
    Clock,
    Gauge,
    ChevronRight,
    ChevronDown,
    UserPlus,
    Users,
    Mods,
    Settings,
    Rename,
    Trash,
    Monitor,
    Check,
    Play,
    Stop,
    More,
    Back,
    Preset1,
    Preset2,
    Preset3,
    Preset4,
    Preset6,
    Zoom,
    Keyboard,
    Warn,
    Error,
    Restart,
    Branch,
    Diff,
    File,
    Folder,
    FolderOpen,
    Activity,
    Pin,
    Settle,
    Snooze,
    ArrowUp,
    Shield,
    Login,
    User,
    Feedback,
    Terminal,
    PullRequest,
    PrDraft,
    PrMerged,
    PrClosed,
}

impl Glyph {
    /// Its name in the one icon set (`icons_svg.rs`).
    fn name(self) -> &'static str {
        match self {
            Glyph::Plus => "Plus",
            Glyph::Close => "Close",
            Glyph::Minimize => "Minimize",
            Glyph::Maximize => "Maximize",
            Glyph::Compose => "Compose",
            Glyph::Search => "Search",
            Glyph::Clock => "Clock",
            Glyph::Gauge => "Gauge",
            Glyph::ChevronRight => "Chevron",
            Glyph::ChevronDown => "ChevronDown",
            Glyph::UserPlus => "UserPlus",
            Glyph::Users => "Users",
            Glyph::Mods => "Mods",
            Glyph::Settings => "Settings",
            Glyph::Rename => "Rename",
            Glyph::Trash => "Trash",
            Glyph::Monitor => "Monitor",
            Glyph::Check => "Check",
            Glyph::Play => "Play",
            Glyph::Stop => "Stop",
            Glyph::More => "More",
            Glyph::Back => "Back",
            Glyph::Preset1 => "Preset1",
            Glyph::Preset2 => "Preset2",
            Glyph::Preset3 => "Preset3",
            Glyph::Preset4 => "Preset4",
            Glyph::Preset6 => "Preset6",
            Glyph::Zoom => "Zoom",
            Glyph::Keyboard => "Keyboard",
            Glyph::Warn => "Warn",
            Glyph::Error => "Error",
            Glyph::Restart => "Restart",
            Glyph::Branch => "Branch",
            Glyph::Diff => "Diff",
            Glyph::File => "File",
            Glyph::Folder => "Folder",
            Glyph::FolderOpen => "FolderOpen",
            Glyph::Activity => "Activity",
            Glyph::Pin => "Pin",
            Glyph::Settle => "Settle",
            Glyph::Snooze => "Snooze",
            Glyph::ArrowUp => "ArrowUp",
            Glyph::Shield => "Shield",
            Glyph::Login => "Login",
            Glyph::User => "User",
            Glyph::Feedback => "Feedback",
            Glyph::Terminal => "Terminal",
            Glyph::PullRequest => "PullRequest",
            Glyph::PrDraft => "PrDraft",
            Glyph::PrMerged => "PrMerged",
            Glyph::PrClosed => "PrClosed",
        }
    }
}

thread_local! {
    static IMAGES: RefCell<HashMap<String, Arc<Image>>> = RefCell::new(HashMap::new());
}

/// One SVG as an image, made once per text (rasterized at 64 px so it stays sharp).
pub(super) fn svg_image(svg: String) -> Arc<Image> {
    IMAGES.with(|m| {
        let mut m = m.borrow_mut();
        if let Some(i) = m.get(&svg) {
            return i.clone();
        }
        let image = Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            svg.clone().into_bytes(),
        ));
        m.insert(svg, image.clone());
        image
    })
}

pub(super) fn hex(c: Hsla) -> (String, f32) {
    let c = Rgba::from(c);
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    (format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b)), c.a)
}

/// The icon at `size` CSS px in `color`.
pub(super) fn glyph(g: Glyph, size: f32, color: Hsla, _bg: Hsla) -> Svg {
    crate::icons::named_or_blank(g.name(), z(size), color)
}

/// A small icon (`.i.s`, 14 px).
pub(super) fn small(g: Glyph, color: Hsla, bg: Hsla) -> Svg {
    glyph(g, 14., color, bg)
}

#[cfg(test)]
mod tests {
    use super::Glyph;

    #[test]
    fn every_glyph_is_in_the_set() {
        for g in [
            Glyph::Plus,
            Glyph::Close,
            Glyph::Minimize,
            Glyph::Maximize,
            Glyph::Compose,
            Glyph::Search,
            Glyph::Clock,
            Glyph::Gauge,
            Glyph::ChevronRight,
            Glyph::ChevronDown,
            Glyph::UserPlus,
            Glyph::Users,
            Glyph::Mods,
            Glyph::Settings,
            Glyph::Rename,
            Glyph::Trash,
            Glyph::Monitor,
            Glyph::Check,
            Glyph::Play,
            Glyph::Stop,
            Glyph::More,
            Glyph::Back,
            Glyph::Preset1,
            Glyph::Preset2,
            Glyph::Preset3,
            Glyph::Preset4,
            Glyph::Preset6,
            Glyph::Zoom,
            Glyph::Keyboard,
            Glyph::Warn,
            Glyph::Error,
            Glyph::Restart,
            Glyph::Branch,
            Glyph::Diff,
            Glyph::File,
            Glyph::Folder,
            Glyph::FolderOpen,
            Glyph::Activity,
            Glyph::Pin,
            Glyph::Settle,
            Glyph::Snooze,
            Glyph::ArrowUp,
            Glyph::Shield,
            Glyph::Login,
            Glyph::User,
            Glyph::Feedback,
            Glyph::Terminal,
            Glyph::PullRequest,
            Glyph::PrDraft,
            Glyph::PrMerged,
            Glyph::PrClosed,
        ] {
            assert!(crate::icons_svg::icon_body(g.name()).is_some(), "{g:?}");
        }
    }
}

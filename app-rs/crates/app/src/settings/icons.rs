//! The settings nav's and the account menu's icons, by name from the one set
//! (`icons_svg.rs`), in any colour.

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
    Plug,
    Server,
    List,
    Tool,
    Terminal,
    Branch,
    Globe,
    Monitor,
    Data,
    Info,
    Search,
    Chevron,
    Check,
}

impl PageIcon {
    fn name(self) -> &'static str {
        match self {
            PageIcon::User => "User",
            PageIcon::Settings => "Settings",
            PageIcon::Sun => "Sun",
            PageIcon::Bell => "Bell",
            PageIcon::Keyboard => "Keyboard",
            PageIcon::Users => "Users",
            PageIcon::Chat => "Chat",
            PageIcon::Gauge => "Gauge",
            PageIcon::Mods => "Mods",
            PageIcon::Plug => "Plug",
            PageIcon::Server => "Server",
            PageIcon::List => "List",
            PageIcon::Tool => "Tool",
            PageIcon::Terminal => "Terminal",
            PageIcon::Branch => "Branch",
            PageIcon::Globe => "Globe",
            PageIcon::Monitor => "Monitor",
            PageIcon::Data => "Data",
            PageIcon::Info => "Info",
            PageIcon::Search => "Search",
            PageIcon::Chevron => "ChevronDown",
            PageIcon::Check => "Check",
        }
    }
}

/// The icon at `size` CSS px (following the app zoom) in `color`.
pub(crate) fn icon(i: PageIcon, size: f32, color: Hsla, _bg: Hsla) -> Svg {
    crate::icons::named_or_blank(i.name(), rems(size / 16.0), color)
}

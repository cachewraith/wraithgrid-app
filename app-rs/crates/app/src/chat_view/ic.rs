//! The React app's icons in the chat (`icons.tsx` via `crate::icons`): tool kinds as in
//! `ToolCard.tsx`, chevrons that turn when open, and the box's buttons.

use gpui_kit::*;
use wraithgrid_chat::ToolKind;

/// `Icon<name>` at `size` px in `color`.
pub(super) fn ic(name: &str, size: f32, color: Hsla) -> AnyElement {
    match crate::icons::react(name, px(size), color) {
        Some(svg) => svg.into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

/// The chevron: pointing right, down when `open`.
pub(super) fn chevron(open: bool, size: f32, color: Hsla) -> AnyElement {
    match crate::icons::react("Chevron", px(size), color) {
        Some(svg) if open => svg
            .with_transformation(Transformation::rotate(radians(std::f32::consts::FRAC_PI_2)))
            .into_any_element(),
        Some(svg) => svg.into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

/// Markdown as `.md` in chat.css: tables are hairlines between rows on no fill, a muted
/// header and no frame or column lines (gpui-component draws a filled, framed grid; its
/// defaults are taken from the theme once at start, so the look is set per text view).
pub(super) fn md_style(muted: Hsla) -> gpui_kit::component::text::TextViewStyle {
    let clear = transparent_black();
    let table = StyleRefinement::default().bg(clear).border_0();
    let table_head = StyleRefinement::default()
        .bg(clear)
        .text_color(muted)
        .font_weight(FontWeight::MEDIUM);
    let table_cell = StyleRefinement::default().border_color(clear);
    gpui_kit::component::text::TextViewStyle {
        table,
        table_head,
        table_cell,
        ..Default::default()
    }
}

/// A tool call's icon by kind (`ToolCard.tsx` `KIND_ICON`).
pub(super) fn tool_icon(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Shell => "Terminal",
        ToolKind::Edit => "Rename",
        ToolKind::Read => "File",
        ToolKind::Search => "Search",
        ToolKind::Web => "Globe",
        ToolKind::Agent => "Sparkle",
        ToolKind::Todo => "List",
        ToolKind::Other => "Tool",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_name_used_exists() {
        for n in [
            "Terminal",
            "Rename",
            "File",
            "Search",
            "Globe",
            "Sparkle",
            "List",
            "Tool",
            "Chevron",
            "Check",
            "Close",
            "Clock",
            "Paperclip",
            "ArrowUp",
            "ArrowDown",
            "Stop",
            "Info",
        ] {
            assert!(crate::icons_svg::react_icon(n).is_some(), "{n}");
        }
    }
}

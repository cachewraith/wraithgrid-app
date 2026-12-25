//! The React app's icons in the chat (`icons.tsx` via `crate::icons`): tool kinds as in
//! `ToolCard.tsx`, chevrons that turn when open, and the box's buttons.

use crate::tokens::cpx;
use gpui_kit::*;
use wraithgrid_chat::ToolKind;

/// `Icon<name>` at `size` px in `color`.
pub(super) fn ic(name: &str, size: f32, color: Hsla) -> AnyElement {
    match crate::icons::named(name, cpx(size), color) {
        Some(svg) => svg.into_any_element(),
        None => div().size(cpx(size)).into_any_element(),
    }
}

/// The chevron: pointing right, down when `open`; it turns when `key`'s fold changes.
pub(super) fn chevron(key: String, open: bool, size: f32, color: Hsla) -> AnyElement {
    match crate::icons::named("Chevron", cpx(size), color) {
        Some(svg) => crate::motion::chevron(key, open, svg),
        None => div().size(cpx(size)).into_any_element(),
    }
}

/// Markdown as `.md` in chat.css (with parts.css/refresh.css over it): tables are hairlines
/// between rows on no fill, a 13px `--fa` header and no frame or column lines; headings one
/// level down (`#` = 17px, `##` = 15.5px, the rest 14px, semibold); 10px between paragraphs;
/// code blocks on `--code-bg` with no border, radius 10, 12px 14px under a 30px head, 12.5px
/// (Settings → Code text size) at 1.55, 1.2 for box-drawing diagrams (`.md-code.diagram`)
/// (gpui-component draws a filled, framed grid and big headings; its defaults are taken from
/// the theme once at start, so the look is set per text view).
pub(super) fn md_style(diagram: bool, cx: &App) -> gpui_kit::component::text::TextViewStyle {
    let clear = transparent_black();
    let fa = crate::theme::faint(cx);
    let table = StyleRefinement::default().bg(clear).border_0();
    let table_head = StyleRefinement::default()
        .bg(clear)
        .text_color(fa)
        .text_size(cpx(13.))
        .font_weight(FontWeight::MEDIUM);
    // `.md-table th, td`: 8px 14px 8px 0, 13px.
    let table_cell = StyleRefinement::default()
        .border_color(clear)
        .pl(px(0.))
        .pr(cpx(14.))
        .py(cpx(8.))
        .text_size(cpx(13.));
    // Long lines wrap whatever Settings → Wrap long code lines says: gpui-base lays a code
    // block's text out at the block's width, so unwrapped text would be cut, not scroll (#242).
    let code_block = StyleRefinement::default()
        .bg(crate::theme::chat_colors(cx).code_block)
        .border_0()
        .rounded(crate::tokens::r3())
        .px(cpx(14.))
        .pt(cpx(30. + 12.))
        .pb(cpx(12.))
        .text_size(cpx(code_size(12.5)))
        .line_height(relative(if diagram { 1.2 } else { 1.55 }));
    gpui_kit::component::text::TextViewStyle {
        table,
        table_head,
        table_cell,
        code_block,
        paragraph_gap: rems(10. / 16.),
        ..Default::default()
    }
    .heading_font_size(|level, _| match level {
        1 => cpx(17.),
        2 => cpx(15.5),
        _ => cpx(14.),
    })
}

/// A text view with the chat's markdown look ([`md_style`]), inline code as `.md code`
/// (parts.css: `--fill2`, 1.5px 6px, radius 6, 0.86em, no border) and quotes as
/// `.md blockquote` (a 2px `--line2` bar, 14px in, `--mu`).
/// `.md-code.diagram`: a fenced block with box-drawing characters (U+2500–U+259F) in `md`.
pub(super) fn has_diagram(md: &str) -> bool {
    let mut fence = false;
    md.lines().any(|l| {
        if l.trim_start().starts_with("```") {
            fence = !fence;
            return false;
        }
        fence && l.chars().any(|c| ('\u{2500}'..='\u{259F}').contains(&c))
    })
}

/// `--code-size`: Settings → Code text size, else `theme` px.
pub(crate) fn code_size(theme: f32) -> f32 {
    let pick = super::prefs::get().code_size;
    if pick > 0. {
        pick
    } else {
        theme
    }
}

/// `text`: the markdown it shows (a message with a diagram sets its code blocks' lines
/// closer, as one style serves all its blocks).
pub(super) fn md(
    view: gpui_kit::component::text::TextView,
    text: &str,
    cx: &App,
) -> gpui_kit::component::text::TextView {
    use gpui_kit::component::ActiveTheme as _;
    let theme = cx.theme();
    let inline = inline_code().bg(theme.foreground.opacity(0.105));
    let quote = StyleRefinement::default()
        .border_color(theme.input)
        .pl(cpx(14.))
        .py(cpx(2.))
        .text_color(theme.muted_foreground);
    view.style(md_style(has_diagram(text), cx))
        .inline_code_style(inline)
        .blockquote_style(quote)
}

/// [`md`] for a sent message (#271): the same look, with inline code's fill set as a
/// highlight, which a chip's own tint (`<mark color>` around code) goes over.
pub(super) fn md_chips(
    view: gpui_kit::component::text::TextView,
    text: &str,
    cx: &App,
) -> gpui_kit::component::text::TextView {
    use gpui_kit::component::ActiveTheme as _;
    let mut style = md_style(has_diagram(text), cx);
    style.inline_code.background_color = Some(cx.theme().foreground.opacity(0.105));
    md(view, text, cx)
        .style(style)
        .inline_code_style(inline_code())
}

/// Inline code's box, without its fill.
fn inline_code() -> StyleRefinement {
    StyleRefinement::default()
        .border_0()
        .rounded(crate::tokens::r2())
        .px(cpx(6.))
        .py(px(1.5))
}

/// A tool call's icon by kind (`ToolCard.tsx` `KIND_ICON`).
pub(crate) fn tool_icon(kind: ToolKind) -> &'static str {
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
            assert!(crate::icons_svg::icon_body(n).is_some(), "{n}");
        }
    }
}

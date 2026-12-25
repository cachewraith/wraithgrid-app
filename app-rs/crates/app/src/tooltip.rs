//! Tooltips that fit the window. gpui-component's `Tooltip::new` lays its text out on one row
//! with no width limit, so a tool step's whole command (a long `python -c` script, a path) ran
//! across and down the whole window. Every tooltip in the app goes through `tip`: long text wraps
//! at a readable width, never wider than the window, and very long text is cut with "…".

use crate::tokens::cpx;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;

/// The widest a tooltip's text gets (about 70 characters at the tooltip's 14px).
const MAX_W: f32 = 520.;
/// Room kept between a tooltip and the window's sides (its 12px margin, padding and border).
const SIDE: f32 = 48.;
/// Longer text is cut: whole lines first, then characters.
const MAX_LINES: usize = 12;
const MAX_CHARS: usize = 800;
/// Text this short sits on one line at its natural width; longer text wraps at the full width.
const ONE_LINE: usize = 60;

/// A tooltip with `text`, wrapped and cut to fit (see the module comment).
pub fn tip(text: impl Into<SharedString>) -> Tooltip {
    let text: SharedString = clamp(&text.into(), MAX_LINES, MAX_CHARS).into();
    let long = text.chars().count() > ONE_LINE || text.contains('\n');
    Tooltip::element(move |window, _| {
        let room = (window.viewport_size().width - px(SIDE)).max(cpx(120.));
        let width: Pixels = px(MAX_W).min(room);
        let body = div().max_w(width).whitespace_normal().child(text.clone());
        // A definite width makes the text wrap; short text keeps its own width.
        if long { body.w(width) } else { body }.into_any_element()
    })
}

/// A tooltip that comes up under what it is about, whose bottom edge is at `bottom`, not at the
/// pointer: a row's own buttons stay in view.
pub fn under(tip: Tooltip, bottom: Pixels, window: &mut Window, cx: &mut App) -> AnyView {
    let down = (bottom - window.mouse_position().y).max(px(0.));
    let tip = tip.build(window, cx);
    cx.new(|_| Under { tip, down }).into()
}

struct Under {
    tip: AnyView,
    down: Pixels,
}

impl Render for Under {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pt(self.down).child(self.tip.clone())
    }
}

/// `text` cut to at most `max_lines` lines and `max_chars` characters, with "…" when anything
/// was dropped. Trailing blank space goes; nothing else changes.
pub fn clamp(text: &str, max_lines: usize, max_chars: usize) -> String {
    let text = text.trim_end();
    let mut out = String::new();
    let mut cut = false;
    for (i, line) in text.split('\n').enumerate() {
        if i == max_lines {
            cut = true;
            break;
        }
        if i > 0 {
            out.push('\n');
        }
        out.push_str(line.trim_end_matches('\r'));
    }
    if out.chars().count() > max_chars {
        out = out.chars().take(max_chars).collect();
        cut = true;
    }
    if cut {
        let kept = out.trim_end().len();
        out.truncate(kept);
        out.push('\u{2026}');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::clamp;

    #[test]
    fn short_text_is_left_alone() {
        assert_eq!(clamp("Copy code", 12, 800), "Copy code");
        assert_eq!(clamp("two\nlines", 12, 800), "two\nlines");
        assert_eq!(clamp("", 12, 800), "");
    }

    #[test]
    fn trailing_space_and_carriage_returns_go() {
        assert_eq!(clamp("a\r\nb\r\n\n  ", 12, 800), "a\nb");
    }

    #[test]
    fn extra_lines_are_cut_with_an_ellipsis() {
        let script = (1..=20)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let got = clamp(&script, 3, 800);
        assert_eq!(got, "line 1\nline 2\nline 3\u{2026}");
    }

    #[test]
    fn long_text_is_cut_by_characters() {
        let long = "x".repeat(2000);
        let got = clamp(&long, 12, 800);
        assert_eq!(got.chars().count(), 801);
        assert!(got.ends_with('\u{2026}'));
    }

    #[test]
    fn cutting_never_splits_a_character() {
        let wide = "é".repeat(50);
        let got = clamp(&wide, 12, 10);
        assert_eq!(got, format!("{}\u{2026}", "é".repeat(10)));
    }

    #[test]
    fn the_reported_command_fits() {
        // The step from the bug report: one long `f=…; python -c "…"` command.
        let cmd = format!(
            "f=\"C:/Users/u/.wraithgrid/accounts/a/projects/{}/tool-results/x.txt\"; python -I -c \"\nimport json,sys\n{}\n\" \"$f\"",
            "p".repeat(120),
            "print(1)\n".repeat(30)
        );
        let got = clamp(&cmd, 12, 800);
        assert!(got.lines().count() <= 12);
        assert!(got.chars().count() <= 801);
        assert!(got.ends_with('\u{2026}'));
    }
}

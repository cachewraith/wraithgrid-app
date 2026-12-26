//! Themes that come with a plugin (ADR 0007, section 2). They go through the same checks as a
//! theme file and two more, because nobody looked at them in the editor: text and surfaces are
//! opaque, and every text can be read on what it sits on, as it is drawn. So a theme can't hide
//! the account chip or a permission dialog.

use wraithgrid_themes::{resolve_draft, Rgba, TerminalPalette, ThemeFile};

fn luminance(c: Rgba) -> f64 {
    let part = |v: f32| {
        let s = f64::from(v);
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b)
}

fn ratio(a: Rgba, b: Rgba) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `top` as it looks laid over an opaque `under`.
fn over(top: Rgba, under: Rgba) -> Rgba {
    let mix = |t: f32, u: f32| t * top.a + u * (1. - top.a);
    Rgba {
        r: mix(top.r, under.r),
        g: mix(top.g, under.g),
        b: mix(top.b, under.b),
        a: 1.,
    }
}

/// Whether the app stays usable in this theme; the first thing that isn't readable, in words.
pub fn readable(t: &ThemeFile) -> Result<(), String> {
    let c = resolve_draft(t, TerminalPalette::Match).colors;
    let solid = [
        ("background", c.bg),
        ("sidebar", c.sidebar),
        ("panel", c.panel),
        ("raised", c.raised),
        ("text", c.text),
        ("muted", c.muted),
        ("accentFill", c.accent_fill),
        ("onAccent", c.on_accent),
    ];
    if let Some((name, _)) = solid.iter().find(|(_, c)| c.a < 1.) {
        return Err(format!(
            "the theme “{}” has a see-through {name} colour.",
            t.name
        ));
    }
    let hover = over(c.hover, c.panel);
    let pairs = [
        ("text", c.text, "the background", c.bg, 4.5),
        ("text", c.text, "the sidebar", c.sidebar, 4.5),
        ("text", c.text, "panels", c.panel, 4.5),
        ("text", c.text, "menus", c.raised, 4.5),
        ("text", c.text, "a row under the mouse", hover, 4.5),
        ("muted text", c.muted, "the background", c.bg, 4.),
        ("muted text", c.muted, "panels", c.panel, 4.),
        ("muted text", c.muted, "menus", c.raised, 4.),
        ("muted text", c.muted, "a row under the mouse", hover, 4.),
        ("button text", c.on_accent, "buttons", c.accent_fill, 3.),
        ("errors", over(c.err, c.bg), "the background", c.bg, 3.),
        ("warnings", over(c.warn, c.bg), "the background", c.bg, 3.),
    ];
    for (what, fg, place, bg, need) in pairs {
        let r = ratio(fg, bg);
        if r < need {
            return Err(format!(
                "the theme “{}” can't be read: {what} on {place} has a contrast of {:.1}, and needs {need}.",
                t.name,
                (r * 10.).floor() / 10.
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wraithgrid_themes::built_in_themes;

    #[test]
    fn our_own_themes_pass() {
        let bad: Vec<_> = (built_in_themes().iter())
            .filter_map(|t| readable(&t.theme).err())
            .collect();
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn a_theme_that_hides_text_is_refused() {
        let mut t = built_in_themes()[0].theme.clone();
        t.colors.muted = Some(t.colors.bg.clone());
        assert!(readable(&t).unwrap_err().contains("muted text"));
        let mut t = built_in_themes()[0].theme.clone();
        t.colors.text = "#ffffff00".into();
        assert!(readable(&t).unwrap_err().contains("see-through"));
        let mut t = built_in_themes()[0].theme.clone();
        t.colors.hover = Some(t.colors.text.clone());
        assert!(readable(&t).is_err());
    }
}

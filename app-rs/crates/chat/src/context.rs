//! How full a chat's context is ([`crate::ChatEvent::Context`]): the meter under the message
//! box and the "Start fresh with memory" suggestion. Every message re-sends the whole context,
//! so a long chat costs more per turn even when cached. Pure.

/// A model's window when the CLI doesn't say: 200k tokens, 1M for a `[1m]` model id.
pub const DEFAULT_WINDOW: u64 = 200_000;
pub const LONG_WINDOW: u64 = 1_000_000;
/// From this share of the window the meter turns amber and Start fresh is suggested.
pub const LONG_AT: u32 = 60;
/// From this share it turns red.
pub const FULL_AT: u32 = 85;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextLevel {
    Fine,
    Long,
    Full,
}

/// The window: what the CLI reported, else by the model id.
pub fn context_window(model: Option<&str>, reported: Option<u64>) -> u64 {
    if let Some(w) = reported.filter(|w| *w > 0) {
        return w;
    }
    let m = model.unwrap_or("").to_ascii_lowercase();
    if m.contains("[1m]") || m.ends_with("-1m") {
        LONG_WINDOW
    } else {
        DEFAULT_WINDOW
    }
}

/// The share of the window used, 0–100 (more than full counts as 100).
pub fn context_percent(tokens: u64, window: u64) -> u32 {
    if window == 0 {
        return 0;
    }
    ((tokens.saturating_mul(100) / window).min(100)) as u32
}

pub fn context_level(tokens: u64, window: u64) -> ContextLevel {
    match context_percent(tokens, window) {
        p if p >= FULL_AT => ContextLevel::Full,
        p if p >= LONG_AT => ContextLevel::Long,
        _ => ContextLevel::Fine,
    }
}

/// Tokens the short way: `840`, `84k`, `1.2M`.
pub fn short_tokens(n: u64) -> String {
    if n < 1000 {
        n.to_string()
    } else if n < 1_000_000 {
        format!("{}k", (n + 500) / 1000)
    } else {
        let m = format!("{:.1}", n as f64 / 1e6);
        format!("{}M", m.trim_end_matches(".0"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows() {
        assert_eq!(context_window(None, None), 200_000);
        assert_eq!(context_window(Some("opus"), None), 200_000);
        assert_eq!(context_window(Some("claude-opus-5-5[1m]"), None), 1_000_000);
        assert_eq!(context_window(Some("sonnet"), Some(1_000_000)), 1_000_000);
        assert_eq!(context_window(Some("gpt"), Some(0)), 200_000);
    }

    #[test]
    fn levels_and_percent() {
        let w = 200_000;
        assert_eq!(context_percent(84_000, w), 42);
        assert_eq!(context_level(84_000, w), ContextLevel::Fine);
        assert_eq!(context_level(119_999, w), ContextLevel::Fine);
        assert_eq!(context_level(120_000, w), ContextLevel::Long);
        assert_eq!(context_level(170_000, w), ContextLevel::Full);
        assert_eq!(context_percent(900_000, w), 100);
        assert_eq!(context_percent(5, 0), 0);
        assert_eq!(context_level(170_000, 1_000_000), ContextLevel::Fine);
    }

    #[test]
    fn short() {
        assert_eq!(short_tokens(840), "840");
        assert_eq!(short_tokens(84_321), "84k");
        assert_eq!(short_tokens(1_000_000), "1M");
        assert_eq!(short_tokens(1_234_567), "1.2M");
    }
}

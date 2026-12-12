//! The React app's fonts, bundled (`@fontsource/geist`, `@fontsource/jetbrains-mono`, OFL):
//! Geist for the UI (400/500/600/700) and JetBrains Mono for code, latin subsets converted
//! to TTF with one family name each so GPUI picks the real weights instead of faking them.
//! Without them GPUI fell back to the system sans, with no real medium or bold.

use std::borrow::Cow;

use gpui_kit::*;

/// `--font-ui`.
pub const UI: &str = "Geist";
/// `--font-mono`.
pub const MONO: &str = "JetBrains Mono";

pub fn load(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-400.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-500.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-600.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-700.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-400.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMono-700.ttf")),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("wraithgrid: couldn't load the bundled fonts: {e}");
    }
}

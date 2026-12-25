//! The interface's language in the window (#287): takes the `language` option when the config
//! changes, brings in the font its letters need, and draws every window again, so a choice
//! shows at once. Until the font is there the interface stays English: boxes help nobody.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::input::InputState;
use gpui_kit::*;
use wraithgrid_core::paths::current_user_data_dir;
use wraithgrid_core::ui_fonts::{for_lang, LangFont};
use wraithgrid_i18n::{t, Lang};

/// The family of `assets/fonts/LanguageNames.ttf`.
pub const NAMES: &str = "Wraithgrid Language Names";

/// How the font of the chosen language is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum FontState {
    Ready,
    /// This computer has none and it isn't downloaded.
    Missing,
    Loading(u8),
    Failed(String),
}

struct Current {
    /// The language chosen (or the system's), which shows once its font is there.
    chosen: Lang,
    /// The family for the letters Geist lacks.
    family: Option<&'static str>,
    /// Languages whose downloaded font was added to this run.
    added: Vec<Lang>,
    /// Downloads under way, with their percent.
    loading: Vec<(Lang, u8)>,
    failed: Option<(Lang, String)>,
}

impl Global for Current {}

fn fonts_dir() -> PathBuf {
    current_user_data_dir().join("fonts")
}

/// Takes the language from the config's prefs (like `motion::sync`).
pub fn sync(prefs: &serde_json::Map<String, serde_json::Value>, cx: &mut App) {
    let chosen = Lang::from_setting(wraithgrid_core::prefs::text(prefs, "language"));
    match cx.try_global::<Current>() {
        Some(c) if c.chosen == chosen => return,
        Some(_) => cx.global_mut::<Current>().chosen = chosen,
        None => cx.set_global(Current {
            chosen,
            family: None,
            added: vec![],
            loading: vec![],
            failed: None,
        }),
    }
    show(cx);
}

/// Shows the chosen language if its letters can be drawn, else English.
fn show(cx: &mut App) {
    let chosen = cx.global::<Current>().chosen;
    let family = for_lang(chosen).map(|f| family(chosen, f, cx));
    let shown = if family == Some(None) {
        Lang::En
    } else {
        chosen
    };
    cx.global_mut::<Current>().family = family.flatten();
    wraithgrid_i18n::set(shown);
    // The words of gpui-component's own controls (it has some of the languages, else English).
    gpui_kit::component::set_locale(shown.code());
    cx.refresh_windows();
}

/// The family with a language's letters: the computer's, else the downloaded one.
fn family(lang: Lang, font: &'static LangFont, cx: &mut App) -> Option<&'static str> {
    if let Some(f) = font.installed(&cx.text_system().all_font_names()) {
        return Some(f);
    }
    if cx.global::<Current>().added.contains(&lang) {
        return Some(font.family);
    }
    let files: Vec<Cow<'static, [u8]>> = font
        .downloaded(&fonts_dir())?
        .iter()
        .map(|p| std::fs::read(p).map(Cow::Owned))
        .collect::<Result<_, _>>()
        .ok()?;
    if let Err(e) = cx.text_system().add_fonts(files) {
        eprintln!(
            "wraithgrid: couldn't load the font for {}: {e}",
            lang.code()
        );
        return None;
    }
    cx.global_mut::<Current>().added.push(lang);
    Some(font.family)
}

/// The language chosen, and how its font is doing.
pub fn state(cx: &App) -> (Lang, FontState) {
    let Some(c) = cx.try_global::<Current>() else {
        return (Lang::En, FontState::Ready);
    };
    let loading = c.loading.iter().find(|(l, _)| *l == c.chosen);
    let state = match (loading, &c.failed) {
        _ if c.family.is_some() || for_lang(c.chosen).is_none() => FontState::Ready,
        (Some((_, percent)), _) => FontState::Loading(*percent),
        (_, Some((l, e))) if *l == c.chosen => FontState::Failed(e.clone()),
        _ => FontState::Missing,
    };
    (c.chosen, state)
}

/// Downloads the font of a language the user has just chosen, unless there is one. Never called
/// but for a click: nothing is fetched because of a system's language.
pub fn get_font(lang: Lang, cx: &mut App) {
    let Some(font) = for_lang(lang) else { return };
    if font.installed(&cx.text_system().all_font_names()).is_some()
        || font.downloaded(&fonts_dir()).is_some()
        || cx
            .try_global::<Current>()
            .is_none_or(|c| c.loading.iter().any(|(l, _)| *l == lang))
    {
        return;
    }
    let c = cx.global_mut::<Current>();
    c.loading.push((lang, 0));
    c.failed = None;
    cx.refresh_windows();
    let percent = Arc::new(AtomicU8::new(0));
    let done: Arc<Mutex<Option<Result<(), String>>>> = Arc::default();
    std::thread::spawn({
        let (percent, done) = (percent.clone(), done.clone());
        move || {
            let result = font.download(&fonts_dir(), &mut |p| percent.store(p, Ordering::Relaxed));
            *done.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
        }
    });
    cx.spawn(async move |cx| loop {
        cx.background_executor()
            .timer(Duration::from_millis(200))
            .await;
        let result = done.lock().unwrap_or_else(|e| e.into_inner()).take();
        let over = result.is_some();
        cx.update(|cx| {
            let c = cx.global_mut::<Current>();
            c.loading.retain(|(l, _)| *l != lang);
            if !over {
                c.loading.push((lang, percent.load(Ordering::Relaxed)));
            }
            if let Some(Err(e)) = result {
                c.failed = Some((lang, e));
            }
            if over {
                show(cx);
            } else {
                cx.refresh_windows();
            }
        });
        if over {
            break;
        }
    })
    .detach();
}

/// The fonts for the letters Geist lacks, on a window's outermost element. Nothing while the
/// bundled font has them all, so other languages draw as before.
pub fn fallbacks<E: Styled>(el: E, cx: &App) -> E {
    match cx.try_global::<Current>().and_then(|c| c.family) {
        Some(f) => el.font(with_fallbacks(vec![f.to_string()])),
        None => el,
    }
}

/// [`fallbacks`] with the letters of every language's own name, for the list of languages.
pub fn name_fonts<E: Styled>(el: E, cx: &App) -> E {
    let own = cx.try_global::<Current>().and_then(|c| c.family);
    let list = std::iter::once(NAMES).chain(own).map(str::to_string);
    el.font(with_fallbacks(list.collect()))
}

fn with_fallbacks(list: Vec<String>) -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(list)),
        ..font(crate::fonts::ui())
    }
}

/// The grey text last given to each box by [`placeholder`] (the box doesn't tell).
#[derive(Default)]
struct Placeholders(HashMap<EntityId, SharedString>);

impl Global for Placeholders {}

/// A text box's grey text, which the box keeps: called where the box is drawn, so it follows
/// the language.
pub fn placeholder(
    input: &Entity<InputState>,
    text: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let (id, text) = (input.entity_id(), text.into());
    let known = &mut cx.default_global::<Placeholders>().0;
    let was = known.insert(id, text.clone());
    if was.as_ref() != Some(&text) {
        input.update(cx, |i, cx| i.set_placeholder(text, window, cx));
    }
    if was.is_none() {
        cx.observe_release(input, move |_, cx| {
            cx.default_global::<Placeholders>().0.remove(&id);
        })
        .detach();
    }
}

/// A line height with room for the language's letters (`Lang::line_height`).
pub fn line_height(latin: f32) -> DefiniteLength {
    relative(wraithgrid_i18n::lang().line_height(latin))
}

/// How long ago, for a narrow place: `now`, `5m`, `3h`, `2d`, `4w`.
pub fn ago(then: i64, now: i64) -> String {
    let s = ((now - then) / 1000).max(0);
    match s {
        0..=59 => t!("now").into(),
        60..=3599 => t!("{n}m", n = s / 60),
        3600..=86_399 => t!("{n}h", n = s / 3600),
        86_400..=604_799 => t!("{n}d", n = s / 86_400),
        _ => t!("{n}w", n = s / 604_800),
    }
}

/// [`ago`]'s text in a sentence: "just now", "5m ago".
pub fn ago_words(ago: &str) -> String {
    if ago == t!("now") {
        t!("just now").into()
    } else {
        t!("{ago} ago", ago = ago)
    }
}

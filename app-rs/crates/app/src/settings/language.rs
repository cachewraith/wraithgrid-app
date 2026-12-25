//! Settings → General → Language (#287): the system's or one of the app's, each by its own name.
//! All but English are marked Beta until a fluent speaker has read them in the running app.

use gpui_kit::*;
use serde_json::Value;
use wraithgrid_i18n::{decimal, mark, percent, t, tr, Lang};

use super::{set_row, small_button, z, SettingsView};
use crate::lang::{self, FontState};

/// The row's title, in `pages.rs`.
pub(super) const TITLE: &str = mark!("Language");

/// "ខ្មែរ · Beta".
fn name(lang: Lang) -> String {
    if lang.beta() {
        format!("{} · {}", lang.native_name(), t!("Beta"))
    } else {
        lang.native_name().to_string()
    }
}

/// The choices, in the order of the `language` option: the system's first.
fn options(system: Lang) -> Vec<String> {
    std::iter::once(format!("{} ({})", t!("System"), name(system)))
        .chain(Lang::ALL.into_iter().map(name))
        .collect()
}

fn megabytes(bytes: u64) -> String {
    decimal(bytes as f64 / 1e6, 0)
}

/// The line under the title.
fn about(lang: Lang, font: &FontState) -> String {
    match font {
        FontState::Loading(p) => t!(
            "Downloading the letters for {language}: {percent}. English until then.",
            language = lang.native_name(),
            percent = percent(*p as i64)
        ),
        FontState::Missing => t!(
            "This computer has no font with the letters of {language}.",
            language = lang.native_name()
        ),
        FontState::Failed(e) => t!("Could not download the font: {error}", error = e),
        FontState::Ready if lang.beta() => {
            t!("Beta: no fluent speaker has checked this translation yet.").into()
        }
        FontState::Ready => t!("What you and the agents write is not translated.").into(),
    }
}

impl SettingsView {
    pub(super) fn language_row(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (chosen, font) = lang::state(cx);
        let saved = self.pref("language");
        // Unset is the system's.
        let at = saved
            .as_str()
            .and_then(Lang::parse)
            .map_or(0, |l| l as usize + 1);
        let pick = self.select(
            "pick-language",
            tr(TITLE),
            options(Lang::system()),
            Some(at),
            true,
            |this, i, _, cx| {
                let lang = i.checked_sub(1).map(|i| Lang::ALL[i]);
                let code = lang.map_or("system", Lang::code);
                this.set_pref("language", Value::from(code), cx);
                lang::get_font(lang.unwrap_or_else(Lang::system), cx);
            },
            window,
            cx,
        );
        let get = match font {
            FontState::Missing => Some(t!(
                "Download font ({size} MB)",
                size =
                    megabytes(wraithgrid_core::ui_fonts::for_lang(chosen).map_or(0, |f| f.bytes()))
            )),
            FontState::Failed(_) => Some(t!("Try again").to_string()),
            _ => None,
        };
        let button = get.map(|label| {
            small_button("language-font", label, true, cx)
                .on_click(cx.listener(move |_, _, _, cx| lang::get_font(chosen, cx)))
        });
        let control = lang::name_fonts(div(), cx)
            .flex()
            .items_center()
            .gap(z(8.))
            .children(button)
            .child(pick);
        let line = about(chosen, &font);
        // The line may name the language too.
        lang::name_fonts(div(), cx)
            .child(set_row(
                tr(TITLE),
                Some(line.into()),
                false,
                false,
                control,
                cx,
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use wraithgrid_i18n::with;

    #[test]
    fn every_language_is_listed_by_its_own_name_in_the_options_order() {
        let list = options(Lang::Fr);
        assert_eq!(list[0], "System (Français · Beta)");
        assert_eq!(list[1], "English");
        assert_eq!(list[2], "ខ្មែរ · Beta");
        let values = super::super::logic::pref_values("language").unwrap();
        assert_eq!(values.len(), list.len());
        for (l, v) in Lang::ALL.into_iter().zip(&values[1..]) {
            assert_eq!(v, l.code());
        }
        assert!(!list.iter().any(|l| l.contains("ไทย")));
    }

    #[test]
    fn the_line_says_what_the_font_is_doing() {
        let of = |l, f| with(Lang::En, || about(l, &f));
        assert!(of(Lang::Ja, FontState::Loading(40)).contains("日本語: 40%"));
        assert!(of(Lang::Ko, FontState::Missing).contains("한국어"));
        assert!(of(Lang::Ko, FontState::Failed("no route".into())).ends_with(": no route"));
        assert!(of(Lang::Km, FontState::Ready).starts_with("Beta"));
        assert!(!of(Lang::En, FontState::Ready).contains("Beta"));
        assert_eq!(megabytes(9_189_476), "9");
    }
}

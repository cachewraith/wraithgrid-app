//! The languages, and the one shown now.

use std::cell::Cell;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
#[repr(u8)]
pub enum Lang {
    En,
    Km,
    PtBr,
    Id,
    Vi,
    Es,
    Fr,
    De,
    Ja,
    Ko,
    ZhCn,
}

impl Lang {
    /// In the order Settings lists them (build.rs has the same).
    pub const ALL: [Lang; 11] = [
        Lang::En,
        Lang::Km,
        Lang::PtBr,
        Lang::Id,
        Lang::Vi,
        Lang::Es,
        Lang::Fr,
        Lang::De,
        Lang::Ja,
        Lang::Ko,
        Lang::ZhCn,
    ];

    /// The code in the config and in `locales/`.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Km => "km",
            Lang::PtBr => "pt-BR",
            Lang::Id => "id",
            Lang::Vi => "vi",
            Lang::Es => "es",
            Lang::Fr => "fr",
            Lang::De => "de",
            Lang::Ja => "ja",
            Lang::Ko => "ko",
            Lang::ZhCn => "zh-CN",
        }
    }

    /// Its own name, never translated.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Km => "ខ្មែរ",
            Lang::PtBr => "Português (Brasil)",
            Lang::Id => "Bahasa Indonesia",
            Lang::Vi => "Tiếng Việt",
            Lang::Es => "Español",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
            Lang::Ja => "日本語",
            Lang::Ko => "한국어",
            Lang::ZhCn => "简体中文",
        }
    }

    pub fn parse(code: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.code() == code)
    }

    /// No fluent speaker has reviewed it in the running app yet. Take a language out of here
    /// once one has (docs/i18n/README.md).
    pub fn beta(self) -> bool {
        self != Lang::En
    }

    /// A line height (times the text size) with room for the language's letters: Khmer stacks
    /// signs over and under a letter, which touch the next line at a Latin line's height.
    pub fn line_height(self, latin: f32) -> f32 {
        if self == Lang::Km {
            latin.max(1.65)
        } else {
            latin
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Lang::En as u8);

thread_local! {
    static HERE: Cell<Option<Lang>> = const { Cell::new(None) };
}

/// The interface's language.
pub fn lang() -> Lang {
    HERE.get()
        .unwrap_or_else(|| Lang::ALL[CURRENT.load(Ordering::Relaxed) as usize])
}

/// Changes the interface's language; true when it was another one. The window draws again to
/// show it (`app/src/lang.rs`).
pub fn set(lang: Lang) -> bool {
    CURRENT.swap(lang as u8, Ordering::Relaxed) != lang as u8
}

/// Runs `f` with texts in `lang` on this thread: tests, and what must stay English.
pub fn with<R>(lang: Lang, f: impl FnOnce() -> R) -> R {
    struct Back(Option<Lang>);
    impl Drop for Back {
        fn drop(&mut self) {
            HERE.set(self.0);
        }
    }
    let _back = Back(HERE.replace(Some(lang)));
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_the_order_is_the_enums() {
        for (i, l) in Lang::ALL.into_iter().enumerate() {
            assert_eq!(l as usize, i);
            assert_eq!(Lang::parse(l.code()), Some(l));
            assert!(!l.native_name().is_empty());
        }
        assert_eq!(Lang::parse("th"), None);
        assert!(!Lang::En.beta());
        assert!(Lang::Km.beta());
    }

    #[test]
    fn with_is_put_back_even_after_a_panic() {
        assert_eq!(with(Lang::Km, lang), Lang::Km);
        let _ = std::panic::catch_unwind(|| with(Lang::De, || panic!("x")));
        assert_eq!(HERE.get(), None);
    }
}

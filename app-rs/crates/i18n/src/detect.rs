//! What the system is set to. Only its first choice counts, so a system in Thai, which the app
//! doesn't have, is English whatever comes second.

use crate::Lang;

/// The app's language for the system's: a locale as `pt-BR`, `pt_BR.UTF-8` or `zh-Hans-SG`.
/// Portuguese of any country is the Brazilian; Traditional Chinese is not offered.
pub fn detect(locale: Option<&str>) -> Lang {
    let Some(locale) = locale else {
        return Lang::En;
    };
    let locale = locale.split(['.', '@']).next().unwrap_or("").to_lowercase();
    let mut parts = locale.split(['-', '_']);
    let language = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    match language {
        "km" => Lang::Km,
        "pt" => Lang::PtBr,
        // "in": what old Java and Android systems call Indonesian.
        "id" | "in" => Lang::Id,
        "vi" => Lang::Vi,
        "es" => Lang::Es,
        "fr" => Lang::Fr,
        "de" => Lang::De,
        "ja" => Lang::Ja,
        "ko" => Lang::Ko,
        "zh" if rest.contains(&"hans") => Lang::ZhCn,
        "zh" if rest.iter().any(|r| ["hant", "tw", "hk", "mo"].contains(r)) => Lang::En,
        "zh" => Lang::ZhCn,
        _ => Lang::En,
    }
}

/// The language of messages on Linux, as gettext picks it: LC_ALL, LC_MESSAGES, then LANG;
/// LANGUAGE's first entry over them unless they say C.
pub fn unix_locale(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    let get = |k: &str| env(k).filter(|v| !v.is_empty());
    let set = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| get(k))?;
    let plain = set.split('.').next().unwrap_or("");
    if plain == "C" || plain == "POSIX" {
        return None;
    }
    let first =
        get("LANGUAGE").and_then(|l| l.split(':').find(|p| !p.is_empty()).map(|p| p.to_string()));
    Some(first.unwrap_or(set))
}

impl Lang {
    /// The language for the system's settings.
    pub fn system() -> Lang {
        #[cfg(any(windows, target_os = "macos"))]
        let locale = sys_locale::get_locale();
        #[cfg(not(any(windows, target_os = "macos")))]
        let locale = unix_locale(|k| std::env::var(k).ok());
        detect(locale.as_deref())
    }

    /// The language for the `language` option: a code, or anything else for the system's.
    pub fn from_setting(value: &str) -> Lang {
        Lang::parse(value).unwrap_or_else(Lang::system)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_locales_find_their_language() {
        for (locale, lang) in [
            ("en-US", Lang::En),
            ("km-KH", Lang::Km),
            ("km_KH.UTF-8", Lang::Km),
            ("pt", Lang::PtBr),
            ("pt-PT", Lang::PtBr),
            ("pt_BR.UTF-8", Lang::PtBr),
            ("id_ID", Lang::Id),
            ("in-ID", Lang::Id),
            ("vi-VN", Lang::Vi),
            ("es-419", Lang::Es),
            ("fr_CA", Lang::Fr),
            ("de_DE@euro", Lang::De),
            ("ja-JP", Lang::Ja),
            ("ko-KR", Lang::Ko),
            ("zh", Lang::ZhCn),
            ("zh-CN", Lang::ZhCn),
            ("zh-Hans", Lang::ZhCn),
            ("zh-Hans-HK", Lang::ZhCn),
            ("zh_SG.UTF-8", Lang::ZhCn),
            // Not offered: English.
            ("zh-Hant-TW", Lang::En),
            ("zh_TW", Lang::En),
            ("th-TH", Lang::En),
            ("th_TH.UTF-8", Lang::En),
            ("tlh", Lang::En),
            ("C", Lang::En),
            ("", Lang::En),
        ] {
            assert_eq!(detect(Some(locale)), lang, "{locale}");
        }
        assert_eq!(detect(None), Lang::En);
    }

    #[test]
    fn linux_reads_the_variables_in_gettexts_order() {
        let of = |vars: &[(&str, &str)]| {
            unix_locale(|k| {
                vars.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            })
        };
        assert_eq!(of(&[]), None);
        assert_eq!(of(&[("LANG", "km_KH.UTF-8")]).unwrap(), "km_KH.UTF-8");
        let both = [("LC_MESSAGES", "id_ID"), ("LANG", "km_KH")];
        assert_eq!(of(&both).unwrap(), "id_ID");
        let all = [("LC_ALL", "fr_FR"), ("LC_MESSAGES", "id_ID")];
        assert_eq!(of(&all).unwrap(), "fr_FR");
        // LANGUAGE's first entry only: Thai first is not Portuguese.
        let list = [("LANG", "th_TH.UTF-8"), ("LANGUAGE", "th:pt_BR")];
        assert_eq!(detect(of(&list).as_deref()), Lang::En);
        // C means no translation, whatever LANGUAGE says.
        assert_eq!(of(&[("LC_ALL", "C.UTF-8"), ("LANGUAGE", "km")]), None);
        assert_eq!(of(&[("LC_ALL", ""), ("LANG", "de_DE")]).unwrap(), "de_DE");
    }

    #[test]
    fn a_chosen_language_wins_over_the_system() {
        assert_eq!(Lang::from_setting("km"), Lang::Km);
        assert_eq!(Lang::from_setting("system"), Lang::system());
        assert_eq!(Lang::from_setting("th"), Lang::system());
    }
}

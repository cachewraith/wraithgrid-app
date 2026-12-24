//! Which form of a count a language uses (CLDR's cardinal rules, whole numbers only).

use crate::Lang;

/// CLDR's categories the languages here have.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Plural {
    One,
    Many,
    Other,
}

impl Plural {
    pub fn name(self) -> &'static str {
        match self {
            Plural::One => "one",
            Plural::Many => "many",
            Plural::Other => "other",
        }
    }
}

impl Lang {
    /// The forms a count needs in `locales/`. Portuguese, Spanish and French may also give
    /// `many` (a round million: "1 000 000 de jetons"); without it `other` is used.
    pub fn plurals(self) -> &'static [Plural] {
        match self {
            Lang::En | Lang::De | Lang::PtBr | Lang::Es | Lang::Fr => &[Plural::One, Plural::Other],
            Lang::Km | Lang::Id | Lang::Vi | Lang::Ja | Lang::Ko | Lang::ZhCn => &[Plural::Other],
        }
    }
}

pub fn plural_of(lang: Lang, n: i64) -> Plural {
    let n = n.unsigned_abs();
    let million = n != 0 && n.is_multiple_of(1_000_000);
    match lang {
        Lang::En | Lang::De if n == 1 => Plural::One,
        Lang::Es if n == 1 => Plural::One,
        // None is singular too: "0 conta", "0 compte".
        Lang::PtBr | Lang::Fr if n <= 1 => Plural::One,
        Lang::PtBr | Lang::Es | Lang::Fr if million => Plural::Many,
        _ => Plural::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_cldr() {
        use Plural::*;
        // From ICU 78 (`Intl.PluralRules`) for 0, 1, 2, 1000000.
        for (lang, want) in [
            (Lang::En, [Other, One, Other, Other]),
            (Lang::Km, [Other, Other, Other, Other]),
            (Lang::PtBr, [One, One, Other, Many]),
            (Lang::Id, [Other, Other, Other, Other]),
            (Lang::Vi, [Other, Other, Other, Other]),
            (Lang::Es, [Other, One, Other, Many]),
            (Lang::Fr, [One, One, Other, Many]),
            (Lang::De, [Other, One, Other, Other]),
            (Lang::Ja, [Other, Other, Other, Other]),
            (Lang::Ko, [Other, Other, Other, Other]),
            (Lang::ZhCn, [Other, Other, Other, Other]),
        ] {
            let got = [0, 1, 2, 1_000_000].map(|n| plural_of(lang, n));
            assert_eq!(got, want, "{lang:?}");
        }
    }
}

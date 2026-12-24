//! The interface in the user's language (#287). The English text is the key, so a call site
//! reads as it did (`t!("Search accounts")`), a text nobody translated shows in English, and
//! making a string translatable is wrapping it. The place in the tables is worked out by the
//! compiler: drawing a text costs one array read.
//!
//! - `t!("Unpin {path}", path = p)`: a text, with named values (checked by the compiler).
//! - `tn!(n, "{n} account", "{n} accounts")`: a count, by the language's plural rule.
//! - `tc!("button", "Open")`: a text whose English word means two things.
//! - `t_rich!("Continue as {name}?", name = n)`: also says where each value ended up, to style it.
//! - `mark!("Ask each time")` in a const table, drawn with `tr(text)`.
//! - `num`, `percent`, `time`, `day`, `date`…: numbers and dates.
//!
//! What agents read (prompts, the handoff, memory) stays English: never wrap it.
//! Texts are in `locales/<area>/<language>.json`; docs/i18n/README.md says how to add one.

mod detect;
mod format;
mod lang;
mod plural;
pub mod scan;
mod texts;

pub use detect::{detect, unix_locale};
pub use format::{date, day, day_time, decimal, long_date, num, percent, time, weekday, Clock};
pub use lang::{lang, set, with, Lang};
pub use plural::{plural_of, Plural};
pub use texts::{check_args, fill, find, has, rich, text, text_n, tr, Args, Rich, MISSING};

/// A text in the interface's language: `&'static str`, or a `String` when it has values.
///
/// ```
/// assert_eq!(wraithgrid_i18n::t!("Unpin {path}", path = "~/a"), "Unpin ~/a");
/// ```
/// A value the text has no place for, or a place without a value, doesn't build:
/// ```compile_fail
/// wraithgrid_i18n::t!("Unpin {path}", folder = "~/a");
/// ```
/// ```compile_fail
/// wraithgrid_i18n::t!("Unpin {path}");
/// ```
#[macro_export]
macro_rules! t {
    ($text:literal $(,)?) => {{
        const _: () = $crate::check_args($text, &[]);
        const AT: usize = $crate::find($text);
        $crate::text(AT, $text)
    }};
    ($text:literal, $($name:ident = $value:expr),+ $(,)?) => {{
        const _: () = $crate::check_args($text, &[$(stringify!($name)),+]);
        const AT: usize = $crate::find($text);
        $crate::fill(
            $crate::text(AT, $text),
            &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+],
        )
    }};
}

/// Like [`t!`], for an English text with two meanings: `tc!("button", "Open")`. Its key in the
/// files is `Open @button`.
#[macro_export]
macro_rules! tc {
    ($context:literal, $text:literal $(,)?) => {{
        const _: () = $crate::check_args($text, &[]);
        const AT: usize = $crate::find(concat!($text, " @", $context));
        $crate::text(AT, $text)
    }};
    ($context:literal, $text:literal, $($name:ident = $value:expr),+ $(,)?) => {{
        const _: () = $crate::check_args($text, &[$(stringify!($name)),+]);
        const AT: usize = $crate::find(concat!($text, " @", $context));
        $crate::fill(
            $crate::text(AT, $text),
            &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+],
        )
    }};
}

/// A count: the English for one and for any other number, `{n}` being the number itself
/// (grouped as the language writes it). Its key in the files is `<one> | <other>`.
#[macro_export]
macro_rules! tn {
    ($n:expr, $one:literal, $other:literal $(, $name:ident = $value:expr)* $(,)?) => {{
        const _: () = $crate::check_args($other, &["n" $(, stringify!($name))*]);
        const _: () = $crate::check_args($one, &["n" $(, stringify!($name))*]);
        const AT: usize = $crate::find(concat!($one, " | ", $other));
        let n = $n as i64;
        $crate::fill(
            $crate::text_n(AT, n, $one, $other),
            &[("n", &$crate::num(n) as &dyn ::std::fmt::Display)
              $(, (stringify!($name), &$value as &dyn ::std::fmt::Display))*],
        )
    }};
}

/// Like [`t!`] with values, and where each value is in the result ([`Rich`]).
#[macro_export]
macro_rules! t_rich {
    ($text:literal, $($name:ident = $value:expr),+ $(,)?) => {{
        const _: () = $crate::check_args($text, &[$(stringify!($name)),+]);
        const AT: usize = $crate::find($text);
        $crate::rich(
            $crate::text(AT, $text),
            &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+],
        )
    }};
}

/// A text kept in a const table and drawn with [`tr`]: itself, but listed for translation. With a
/// context, like [`tc!`]: `mark!("state", "Open")`.
#[macro_export]
macro_rules! mark {
    ($context:literal, $text:literal) => {
        concat!($text, " @", $context)
    };
    ($text:literal) => {
        $text
    };
}

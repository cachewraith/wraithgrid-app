//! What the TS relay code gets from JavaScript itself, done the same way here: string lengths and
//! cuts in UTF-16 units, `String.prototype.trim`, `atob`/`btoa` base64, `Math.round`, the byte
//! size of `JSON.stringify`, and zod's number and null rules for serde.

use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::Engine;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// `string.length`: UTF-16 code units.
pub fn len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// `s.slice(0, n)` in UTF-16 units. A surrogate pair the cut would split is left out whole (JS
/// would keep its lone first half), so the result may be one unit shorter than JS's.
pub fn prefix(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

/// `s.slice(-n)` in UTF-16 units (n > 0); a split surrogate pair is left out whole.
pub fn suffix(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices().rev() {
        units += c.len_utf16();
        if units > n {
            return &s[i + c.len_utf8()..];
        }
    }
    s
}

/// JS's WhiteSpace + LineTerminator (what `trim()` removes). Not Rust's `char::is_whitespace`:
/// JS trims U+FEFF and keeps U+0085.
fn js_space(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{D}'
            | ' '
            | '\u{A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

/// `s.trim()`.
pub fn trim(s: &str) -> &str {
    s.trim_matches(js_space)
}

/// `Math.round`: halves go up (towards +∞).
pub fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `TextDecoder` drops one leading byte order mark.
pub fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{FEFF}').unwrap_or(s)
}

/// `new TextEncoder().encode(JSON.stringify(v)).length`. serde_json escapes strings as
/// `JSON.stringify` does, and every number here is an integer (or written as JS writes it).
pub fn json_size<T: Serialize + ?Sized>(v: &T) -> usize {
    serde_json::to_vec(v).map(|b| b.len()).unwrap_or(usize::MAX)
}

/// `btoa(bytes)` made base64url without padding.
pub fn b64u(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// `atob` of base64url (charset already checked by the caller): padding optional, non-zero
/// trailing bits allowed as `atob` allows them; a length of 4k+1 fails as it does there.
pub fn from_b64u(text: &str) -> Option<Vec<u8>> {
    const ATOB: GeneralPurpose = GeneralPurpose::new(
        &alphabet::URL_SAFE,
        GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    ATOB.decode(text).ok()
}

/// `/^[A-Za-z0-9_-]*$/`.
pub fn is_b64u(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `/^[A-Za-z0-9+/]*={0,2}$/` (with at least `min` characters before the padding).
pub fn is_b64(text: &str, min: usize) -> bool {
    let body = text.trim_end_matches('=');
    text.len() - body.len() <= 2
        && body.len() >= min
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

// ---- serde: zod's number and null rules -------------------------------------------------------

/// `Number.MAX_SAFE_INTEGER`: zod 4's `.int()` takes only safe integers.
pub const MAX_SAFE: i64 = (1 << 53) - 1;

struct IntVisitor;

impl serde::de::Visitor<'_> for IntVisitor {
    type Value = i64;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a safe integer")
    }

    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<i64, E> {
        if (-MAX_SAFE..=MAX_SAFE).contains(&v) {
            Ok(v)
        } else {
            Err(E::custom("not a safe integer"))
        }
    }

    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<i64, E> {
        if v <= MAX_SAFE as u64 {
            Ok(v as i64)
        } else {
            Err(E::custom("not a safe integer"))
        }
    }

    // `1.0` and `1e3` are integers to JS.
    fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<i64, E> {
        if v.is_finite() && v.fract() == 0.0 && v.abs() <= MAX_SAFE as f64 {
            Ok(v as i64)
        } else {
            Err(E::custom("not a safe integer"))
        }
    }
}

/// `z.number().int()`.
pub fn int<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    d.deserialize_any(IntVisitor)
}

/// `z.number().int().optional()` (with `#[serde(default)]`): present means a number, never null.
pub fn some_int<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    int(d).map(Some)
}

/// `.optional()` without `.nullable()` (with `#[serde(default)]`): null is refused.
pub fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// `.nullable()` without `.optional()`: the key must be there (serde would take a missing one as
/// None by itself).
pub fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}

/// `.nullable().optional()` (with `#[serde(default)]`): None missing, Some(None) null.
pub fn tristate<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

struct NumberVisitor;

impl serde::de::Visitor<'_> for NumberVisitor {
    type Value = f64;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a number")
    }
    fn visit_i64<E>(self, v: i64) -> Result<f64, E> {
        Ok(v as f64)
    }
    fn visit_u64<E>(self, v: u64) -> Result<f64, E> {
        Ok(v as f64)
    }
    fn visit_f64<E>(self, v: f64) -> Result<f64, E> {
        Ok(v)
    }
}

/// `z.number().nullable()`, key required.
pub fn nullable_number<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    struct Opt;
    impl<'de> serde::de::Visitor<'de> for Opt {
        type Value = Option<f64>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a number or null")
        }
        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_any(NumberVisitor).map(Some)
        }
    }
    d.deserialize_option(Opt)
}

/// A number as `JSON.stringify` writes it: integers without `.0`.
pub fn ser_number<S: Serializer>(v: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
    match *v {
        None => s.serialize_none(),
        Some(x) if x.fract() == 0.0 && x.abs() < 1e21 => s.serialize_i64(x as i64),
        Some(x) if x.is_finite() => s.serialize_f64(x),
        // JSON.stringify writes NaN and ±Infinity as null.
        Some(_) => s.serialize_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_lengths_and_cuts() {
        assert_eq!(len("a😀b"), 4);
        assert_eq!(prefix("a😀b", 1), "a");
        assert_eq!(prefix("a😀b", 2), "a"); // JS: "a\ud83d"
        assert_eq!(prefix("a😀b", 3), "a😀");
        assert_eq!(prefix("abc", 10), "abc");
        assert_eq!(suffix("a😀b", 1), "b");
        assert_eq!(suffix("a😀b", 3), "😀b");
        assert_eq!(suffix("abc", 10), "abc");
    }

    #[test]
    fn trims_as_js_does() {
        assert_eq!(trim("\u{FEFF} hi\u{2028}\n"), "hi");
        assert_eq!(trim("\u{85}hi"), "\u{85}hi");
    }

    #[test]
    fn rounds_halves_up() {
        assert_eq!(round(4.5), 5.0);
        assert_eq!(round(-4.5), -4.0);
        assert_eq!(round(4.2), 4.0);
    }

    #[test]
    fn atob_rules() {
        assert_eq!(from_b64u("AQ"), Some(vec![1]));
        assert_eq!(from_b64u("AR"), Some(vec![1])); // trailing bits, as atob
        assert_eq!(from_b64u("A"), None);
        assert!(is_b64("AAAA==", 0) && !is_b64("AA===", 0) && !is_b64("<>", 0));
    }
}

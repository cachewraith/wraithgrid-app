//! Numbers, dates and times as each language writes them: CLDR's short patterns, checked
//! against ICU 78 (`Intl` in Node 24) for the values in the tests. English keeps the app's own
//! day-first dates and 12-hour clock.

use chrono::{Datelike, Timelike};

use crate::{lang, Lang};

const NBSP: char = '\u{a0}';
const NARROW: char = '\u{202f}';

/// Settings → Clock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Clock {
    /// As the language writes times.
    Language,
    H12,
    H24,
}

impl Clock {
    /// The `clock` option's value.
    pub fn parse(pref: &str) -> Clock {
        match pref {
            "12h" => Clock::H12,
            "24h" => Clock::H24,
            _ => Clock::Language,
        }
    }
}

fn separators(l: Lang) -> (char, char) {
    match l {
        Lang::En | Lang::Km | Lang::Ja | Lang::Ko | Lang::ZhCn => (',', '.'),
        Lang::PtBr | Lang::Id | Lang::Vi | Lang::Es | Lang::De => ('.', ','),
        Lang::Fr => (NARROW, ','),
    }
}

/// A whole number: "12,345", "12.345", "12 345".
pub fn num(n: i64) -> String {
    let l = lang();
    let digits = n.unsigned_abs().to_string();
    let mut out = String::from(if n < 0 { "-" } else { "" });
    // Spanish groups from five digits on.
    if digits.len() < if l == Lang::Es { 5 } else { 4 } {
        return out + &digits;
    }
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(separators(l).0);
        }
        out.push(d);
    }
    out
}

/// A number with `places` decimals: "1.5", "1,5".
pub fn decimal(n: f64, places: usize) -> String {
    let text = format!("{:.places$}", n.abs());
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = num(whole.parse().unwrap_or(0));
    if n < 0. && text.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        out.insert(0, '-');
    }
    if !part.is_empty() {
        out.push(separators(lang()).1);
        out.push_str(part);
    }
    out
}

/// "34%", or "34 %" where a space goes before it.
pub fn percent(n: i64) -> String {
    match lang() {
        Lang::Es | Lang::Fr | Lang::De => format!("{}{NBSP}%", num(n)),
        _ => format!("{}%", num(n)),
    }
}

/// A time of day: "3:20 PM", "15:20", "오후 3:20".
pub fn time(t: &impl Timelike, clock: Clock) -> String {
    let l = lang();
    let (h, m) = (t.hour(), t.minute());
    let h12 = match clock {
        Clock::H12 => true,
        Clock::H24 => false,
        Clock::Language => matches!(l, Lang::En | Lang::Km | Lang::Ko),
    };
    let sep = if l == Lang::Id { '.' } else { ':' };
    if !h12 {
        return match (l, clock) {
            (Lang::Es | Lang::Ja, Clock::Language) => format!("{h}{sep}{m:02}"),
            _ => format!("{h:02}{sep}{m:02}"),
        };
    }
    let (pm, hour) = t.hour12();
    let at = format!("{hour}{sep}{m:02}");
    let half = |am: &'static str, p: &'static str| if pm { p } else { am };
    match l {
        Lang::Vi => format!("{at} {}", half("SA", "CH")),
        Lang::Es => format!("{at} {}", half("a.\u{a0}m.", "p.\u{a0}m.")),
        Lang::Ja => format!("{}{at}", half("午前", "午後")),
        Lang::Ko => format!("{} {at}", half("오전", "오후")),
        Lang::ZhCn => format!("{}{at}", half("上午", "下午")),
        _ => format!("{at} {}", half("AM", "PM")),
    }
}

#[rustfmt::skip]
fn months(l: Lang) -> ([&'static str; 12], [&'static str; 12]) {
    match l {
        Lang::En => (
            ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
            ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
        ),
        Lang::Km => {
            const M: [&str; 12] = ["មករា", "កុម្ភៈ", "មីនា", "មេសា", "ឧសភា", "មិថុនា", "កក្កដា", "សីហា", "កញ្ញា", "តុលា", "វិច្ឆិកា", "ធ្នូ"];
            (M, M)
        }
        Lang::PtBr => (
            ["jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.", "nov.", "dez."],
            ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"],
        ),
        Lang::Id => (
            ["Jan", "Feb", "Mar", "Apr", "Mei", "Jun", "Jul", "Agu", "Sep", "Okt", "Nov", "Des"],
            ["Januari", "Februari", "Maret", "April", "Mei", "Juni", "Juli", "Agustus", "September", "Oktober", "November", "Desember"],
        ),
        Lang::Es => (
            ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic"],
            ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"],
        ),
        Lang::Fr => (
            ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."],
            ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"],
        ),
        Lang::De => (
            ["Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.", "Dez."],
            ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"],
        ),
        // Written with the month's number.
        Lang::Vi | Lang::Ja | Lang::Ko | Lang::ZhCn => ([""; 12], [""; 12]),
    }
}

/// The day without its year: "13 Dec", "12月13日".
pub fn day(d: &impl Datelike) -> String {
    let l = lang();
    let (n, m) = (d.day(), d.month());
    let short = months(l).0[d.month0() as usize];
    match l {
        Lang::PtBr => format!("{n} de {short}"),
        Lang::De => format!("{n}. {short}"),
        Lang::Vi => format!("{n} thg {m}"),
        Lang::Ja | Lang::ZhCn => format!("{m}月{n}日"),
        Lang::Ko => format!("{m}월 {n}일"),
        _ => format!("{n} {short}"),
    }
}

/// The day with its year: "13 Dec 2026", "2026年12月13日".
pub fn date(d: &impl Datelike) -> String {
    let y = d.year();
    match lang() {
        Lang::PtBr => format!("{} de {y}", day(d)),
        Lang::Vi => format!("{}, {y}", day(d)),
        Lang::Ja | Lang::ZhCn => format!("{y}年{}", day(d)),
        Lang::Ko => format!("{y}년 {}", day(d)),
        _ => format!("{} {y}", day(d)),
    }
}

/// The day with its month in full: "13 December 2026".
pub fn long_date(d: &impl Datelike) -> String {
    let l = lang();
    let (n, m, y) = (d.day(), d.month(), d.year());
    let long = months(l).1[d.month0() as usize];
    match l {
        Lang::PtBr | Lang::Es => format!("{n} de {long} de {y}"),
        Lang::De => format!("{n}. {long} {y}"),
        Lang::Vi => format!("{n} tháng {m}, {y}"),
        Lang::Ja | Lang::Ko | Lang::ZhCn => date(d),
        _ => format!("{n} {long} {y}"),
    }
}

/// A day and a time: "13 Dec 18:00", "18:00 13 thg 12".
pub fn day_time(t: &(impl Datelike + Timelike), clock: Clock) -> String {
    let (day, time) = (day(t), time(t, clock));
    match lang() {
        Lang::Vi => format!("{time} {day}"),
        Lang::En | Lang::Ja | Lang::Ko | Lang::ZhCn => format!("{day} {time}"),
        _ => format!("{day}, {time}"),
    }
}

/// The day of the week, short: "Mon", "Seg", "月".
#[rustfmt::skip]
pub fn weekday(d: &impl Datelike) -> &'static str {
    let names = match lang() {
        Lang::En => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
        Lang::Km => ["ចន្ទ", "អង្គារ", "ពុធ", "ព្រហ", "សុក្រ", "សៅរ៍", "អាទិត្យ"],
        Lang::PtBr => ["seg.", "ter.", "qua.", "qui.", "sex.", "sáb.", "dom."],
        Lang::Id => ["Sen", "Sel", "Rab", "Kam", "Jum", "Sab", "Min"],
        Lang::Vi => ["Thứ 2", "Thứ 3", "Thứ 4", "Thứ 5", "Thứ 6", "Thứ 7", "CN"],
        Lang::Es => ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"],
        Lang::Fr => ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."],
        Lang::De => ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"],
        Lang::Ja => ["月", "火", "水", "木", "金", "土", "日"],
        Lang::Ko => ["월", "화", "수", "목", "금", "토", "일"],
        Lang::ZhCn => ["周一", "周二", "周三", "周四", "周五", "周六", "周日"],
    };
    names[d.weekday().num_days_from_monday() as usize]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::with;
    use chrono::{NaiveDate, NaiveDateTime};

    fn at(h: u32, m: u32) -> NaiveDateTime {
        // A Thursday.
        NaiveDate::from_ymd_opt(2026, 12, 3)
            .unwrap()
            .and_hms_opt(h, m, 0)
            .unwrap()
    }

    #[test]
    fn times_follow_the_language_and_the_clock_setting() {
        for (l, own, h12, h24) in [
            (Lang::En, "3:05 PM", "3:05 PM", "15:05"),
            (Lang::Km, "3:05 PM", "3:05 PM", "15:05"),
            (Lang::PtBr, "15:05", "3:05 PM", "15:05"),
            (Lang::Id, "15.05", "3.05 PM", "15.05"),
            (Lang::Vi, "15:05", "3:05 CH", "15:05"),
            (Lang::Es, "15:05", "3:05 p.\u{a0}m.", "15:05"),
            (Lang::Fr, "15:05", "3:05 PM", "15:05"),
            (Lang::De, "15:05", "3:05 PM", "15:05"),
            (Lang::Ja, "15:05", "午後3:05", "15:05"),
            (Lang::Ko, "오후 3:05", "오후 3:05", "15:05"),
            (Lang::ZhCn, "15:05", "下午3:05", "15:05"),
        ] {
            with(l, || {
                assert_eq!(time(&at(15, 5), Clock::Language), own);
                assert_eq!(time(&at(15, 5), Clock::H12), h12);
                assert_eq!(time(&at(15, 5), Clock::H24), h24);
            });
        }
        assert_eq!(with(Lang::Es, || time(&at(9, 5), Clock::Language)), "9:05");
        assert_eq!(with(Lang::Fr, || time(&at(9, 5), Clock::Language)), "09:05");
        assert_eq!(with(Lang::En, || time(&at(0, 5), Clock::H12)), "12:05 AM");
        assert_eq!(Clock::parse("locale"), Clock::Language);
        assert_eq!(Clock::parse("24h"), Clock::H24);
    }

    #[test]
    fn dates_follow_the_language() {
        for (l, d, y, long, dt, wd) in [
            (
                Lang::En,
                "3 Dec",
                "3 Dec 2026",
                "3 December 2026",
                "3 Dec 3:05 PM",
                "Thu",
            ),
            (
                Lang::Km,
                "3 ធ្នូ",
                "3 ធ្នូ 2026",
                "3 ធ្នូ 2026",
                "3 ធ្នូ, 3:05 PM",
                "ព្រហ",
            ),
            (
                Lang::PtBr,
                "3 de dez.",
                "3 de dez. de 2026",
                "3 de dezembro de 2026",
                "3 de dez., 15:05",
                "qui.",
            ),
            (
                Lang::Id,
                "3 Des",
                "3 Des 2026",
                "3 Desember 2026",
                "3 Des, 15.05",
                "Kam",
            ),
            (
                Lang::Vi,
                "3 thg 12",
                "3 thg 12, 2026",
                "3 tháng 12, 2026",
                "15:05 3 thg 12",
                "Thứ 5",
            ),
            (
                Lang::Es,
                "3 dic",
                "3 dic 2026",
                "3 de diciembre de 2026",
                "3 dic, 15:05",
                "jue",
            ),
            (
                Lang::Fr,
                "3 déc.",
                "3 déc. 2026",
                "3 décembre 2026",
                "3 déc., 15:05",
                "jeu.",
            ),
            (
                Lang::De,
                "3. Dez.",
                "3. Dez. 2026",
                "3. Dezember 2026",
                "3. Dez., 15:05",
                "Do",
            ),
            (
                Lang::Ja,
                "12月3日",
                "2026年12月3日",
                "2026年12月3日",
                "12月3日 15:05",
                "木",
            ),
            (
                Lang::Ko,
                "12월 3일",
                "2026년 12월 3일",
                "2026년 12월 3일",
                "12월 3일 오후 3:05",
                "목",
            ),
            (
                Lang::ZhCn,
                "12月3日",
                "2026年12月3日",
                "2026年12月3日",
                "12月3日 15:05",
                "周四",
            ),
        ] {
            with(l, || {
                let t = at(15, 5);
                assert_eq!(day(&t), d);
                assert_eq!(date(&t), y);
                assert_eq!(long_date(&t), long);
                assert_eq!(day_time(&t, Clock::Language), dt);
                assert_eq!(weekday(&t), wd);
            });
        }
    }

    #[test]
    fn numbers_follow_the_language() {
        for (l, k, big, pct, dec) in [
            (Lang::En, "1,234", "12,345", "34%", "1,234,567.5"),
            (Lang::Km, "1,234", "12,345", "34%", "1,234,567.5"),
            (Lang::PtBr, "1.234", "12.345", "34%", "1.234.567,5"),
            (Lang::Id, "1.234", "12.345", "34%", "1.234.567,5"),
            (Lang::Vi, "1.234", "12.345", "34%", "1.234.567,5"),
            (Lang::Es, "1234", "12.345", "34\u{a0}%", "1.234.567,5"),
            (
                Lang::Fr,
                "1\u{202f}234",
                "12\u{202f}345",
                "34\u{a0}%",
                "1\u{202f}234\u{202f}567,5",
            ),
            (Lang::De, "1.234", "12.345", "34\u{a0}%", "1.234.567,5"),
            (Lang::Ja, "1,234", "12,345", "34%", "1,234,567.5"),
            (Lang::Ko, "1,234", "12,345", "34%", "1,234,567.5"),
            (Lang::ZhCn, "1,234", "12,345", "34%", "1,234,567.5"),
        ] {
            with(l, || {
                assert_eq!(num(1234), k);
                assert_eq!(num(12_345), big);
                assert_eq!(percent(34), pct);
                assert_eq!(decimal(1_234_567.5, 1), dec);
            });
        }
        assert_eq!(
            (num(0), num(-1234), num(999)),
            ("0".into(), "-1,234".into(), "999".into())
        );
        assert_eq!(num(i64::MIN), "-9,223,372,036,854,775,808");
        assert_eq!(
            (decimal(-0.5, 1), decimal(-0.01, 1), decimal(2., 0)),
            ("-0.5".into(), "0.0".into(), "2".into())
        );
    }
}

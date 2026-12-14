//! Sorting the Usage tables (`UsageView.tsx` `SortTh` / `sortRows`): a header's first click
//! sorts the way that column usually reads (numbers largest first, names A→Z), the next one
//! flips it. Kept apart from the window so the order is unit tested.

use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDir {
    Asc,
    Desc,
}

/// The column a table is sorted by, and which way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort<K> {
    pub key: K,
    pub dir: SortDir,
}

impl<K: Copy + PartialEq> Sort<K> {
    pub fn new(key: K, dir: SortDir) -> Self {
        Sort { key, dir }
    }

    /// After a click on `key`'s header: the same column flips, another starts at `first`.
    pub fn click(self, key: K, first: SortDir) -> Self {
        let dir = if self.key == key {
            match self.dir {
                SortDir::Desc => SortDir::Asc,
                SortDir::Asc => SortDir::Desc,
            }
        } else {
            first
        };
        Sort { key, dir }
    }

    /// `aria-sort` for `key`'s header: None when the table isn't sorted by it.
    pub fn of(&self, key: K) -> Option<SortDir> {
        (self.key == key).then_some(self.dir)
    }
}

/// What a row is sorted on: a number, or words compared without case (`localeCompare` with
/// `sensitivity: 'base'`).
#[derive(Debug, Clone, PartialEq)]
pub enum SortValue {
    Num(f64),
    Text(String),
}

fn compare(a: &SortValue, b: &SortValue) -> Ordering {
    match (a, b) {
        (SortValue::Num(x), SortValue::Num(y)) => x.total_cmp(y),
        (SortValue::Text(x), SortValue::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        // Mixed kinds don't happen within a column; numbers first keeps it total.
        (SortValue::Num(_), SortValue::Text(_)) => Ordering::Less,
        (SortValue::Text(_), SortValue::Num(_)) => Ordering::Greater,
    }
}

/// `rows` ordered by `value` in `dir`; ties keep their order (a stable sort, as JS's).
pub fn sort_rows<T>(rows: &mut [T], value: impl Fn(&T) -> SortValue, dir: SortDir) {
    rows.sort_by(|a, b| {
        let c = compare(&value(a), &value(b));
        match dir {
            SortDir::Asc => c,
            SortDir::Desc => c.reverse(),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Col {
        Name,
        Cost,
    }

    #[test]
    fn a_click_flips_the_column_or_starts_another_its_usual_way() {
        let s = Sort::new(Col::Cost, SortDir::Desc);
        assert_eq!(s.click(Col::Cost, SortDir::Desc).dir, SortDir::Asc);
        assert_eq!(
            s.click(Col::Cost, SortDir::Desc)
                .click(Col::Cost, SortDir::Desc),
            s
        );
        // Names start A→Z, whatever the other column was.
        assert_eq!(
            s.click(Col::Name, SortDir::Asc),
            Sort::new(Col::Name, SortDir::Asc)
        );
        assert_eq!(s.of(Col::Cost), Some(SortDir::Desc));
        assert_eq!(s.of(Col::Name), None);
    }

    #[test]
    fn numbers_largest_first_and_words_without_case() {
        let mut rows = vec![
            ("beta", 2.0),
            ("Alpha", 0.5),
            ("gamma", 9.0),
            ("alpha", 2.0),
        ];
        sort_rows(&mut rows, |r| SortValue::Num(r.1), SortDir::Desc);
        assert_eq!(
            rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            // The two 2.0 rows keep their order (stable).
            vec!["gamma", "beta", "alpha", "Alpha"]
        );
        sort_rows(&mut rows, |r| SortValue::Text(r.0.into()), SortDir::Asc);
        assert_eq!(
            rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            vec!["alpha", "Alpha", "beta", "gamma"]
        );
        sort_rows(&mut rows, |r| SortValue::Text(r.0.into()), SortDir::Desc);
        assert_eq!(rows[0].0, "gamma");
        sort_rows(&mut rows, |r| SortValue::Num(r.1), SortDir::Asc);
        assert_eq!(rows[0].0, "Alpha");
    }

    #[test]
    fn nan_and_mixed_values_never_panic() {
        let mut rows = vec![
            SortValue::Num(f64::NAN),
            SortValue::Text("x".into()),
            SortValue::Num(1.0),
        ];
        sort_rows(&mut rows, |r| r.clone(), SortDir::Asc);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2], SortValue::Text("x".into()));
    }
}

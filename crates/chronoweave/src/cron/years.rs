use crate::core::MAX_YEAR;

// Bit n represents year n. Bit zero is unused.
const WORDS: usize = MAX_YEAR as usize / 64 + 1;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct Years {
    pub(super) bits: [u64; WORDS],
    first: u16,
    last: u16,
    pub(super) explicit: bool,
    pub(super) wildcard: bool,
}

impl Years {
    pub(super) const fn empty(explicit: bool) -> Self {
        Self {
            bits: [0; WORDS],
            first: MAX_YEAR + 1,
            last: 0,
            explicit,
            wildcard: false,
        }
    }

    pub(super) fn previous(&self, year: i32) -> Option<i32> {
        // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "No bit exists outside the cached endpoints; the checked word scan returns None too.")]
        if year < i32::from(self.first) {
            return None;
        }
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The lower guard rejects negative years.")]
        let year = usize::try_from(year.min(
            // #[gamma::skip(expr.increment, tag = "equivalent", reason = "No bit follows the final selected year.")]
            i32::from(self.last),
        ))
        .ok()?;
        let mut index = year / 64;
        let mut bits = *
            // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The preceding year clamp and nonnegative conversion keep the word index within the fixed 157-word array.")]
            self.bits.get(index)?
            & (u64::MAX >> (63 - year % 64));
        loop {
            if bits != 0 {
                return i32::try_from(
                    index * 64 +
                    // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The base-two logarithm of a nonzero u64 is at most sixty-three and fits usize.")]
                    usize::try_from(bits.ilog2()).ok()?,
                )
                .ok();
            }
            while (
                // #[gamma::skip(literal.int_increment, relational.ge_to_gt, tag = "equivalent", reason = "Skipping fewer proven-empty words only repeats part of the same scan.")]
                index >= 4
            ) && self.bits[index - 1]
                | self.bits[index - 2]
                | self.bits[index - 3]
                | self.bits[index - 4]
                == 0
            {
                // #[gamma::skip(literal.int_decrement, literal.int_to_one, tag = "equivalent", reason = "Skipping fewer proven-empty words only repeats part of the same scan.")]
                // #[gamma::skip(literal.int_to_zero, stmt.delete_assign, tag = "timeout", reason = "The sparse year search stalled on empty words.")]
                index -= 4;
            }
            index = index.checked_sub(1)?;
            bits = self.bits[index];
        }
    }
    pub(super) const fn all() -> Self {
        let mut bits = [u64::MAX; WORDS];
        bits[0] &= !1;
        bits[WORDS - 1] = u64::MAX >> (63 - MAX_YEAR % 64);
        Self {
            bits,
            first: 1,
            last: MAX_YEAR,
            explicit: false,
            wildcard: true,
        }
    }

    pub(super) fn insert_range(&mut self, start: usize, end: usize, step: usize) {
        self.first = self
            .first
            .min(u16::try_from(start).expect("validated year"));
        let last = end - (end - start) % step;
        self.last = self.last.max(u16::try_from(last).expect("validated year"));
        if step == 1 {
            for (index, word) in self
                .bits
                .iter_mut()
                .enumerate()
                .take(end / 64 + 1)
                .skip(start / 64)
            {
                #[cfg(test)]
                tests::record_insert();
                let low = if index == start / 64 { start % 64 } else { 0 };
                let high = if index == end / 64 { end % 64 } else { 63 };
                *word |= (u64::MAX << low) & (u64::MAX >> (63 - high));
            }
        } else {
            for year in (start..=end).step_by(step) {
                #[cfg(test)]
                tests::record_insert();
                self.bits[year / 64] |= 1 << (year % 64);
            }
        }
    }

    pub(super) fn contains(&self, year: i32) -> bool {
        let Ok(year) = usize::try_from(year) else {
            return false;
        };
        self.bits
            .get(year / 64)
            .is_some_and(|word| word & (1 << (year % 64)) != 0)
    }

    pub(super) fn next(&self, year: i32) -> Option<i32> {
        // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "No bit exists outside the cached endpoints; the checked word scan returns None too.")]
        if year > i32::from(self.last) {
            return None;
        }
        let year = usize::try_from(year).ok()?.max(
            // #[gamma::skip(expr.decrement, tag = "equivalent", reason = "No year bit precedes the first selected year.")]
            usize::from(self.first),
        );
        let mut index = year / 64;
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "After clamping, a selected year exists in the search direction within the array.")]
        let mut bits = *self.bits.get(index)? & (u64::MAX << (year % 64));
        loop {
            if bits != 0 {
                return i32::try_from(index * 64 + bits.trailing_zeros() as usize).ok();
            }
            // #[gamma::skip(cond.negate, tag = "timeout", reason = "The sparse year search stalled on empty words.")]
            while (
                // #[gamma::skip(arith.add_to_mul, literal.int_increment, tag = "equivalent", reason = "A stricter index guard falls back to individual word loads.")]
                index + 4 < WORDS
            ) && self.bits[index + 1]
                | self.bits[index + 2]
                | self.bits[index + 3]
                | self.bits[index + 4]
                == 0
            {
                // #[gamma::skip(literal.int_decrement, literal.int_to_one, tag = "equivalent", reason = "Skipping fewer proven-empty words only repeats part of the same scan.")]
                // #[gamma::skip(literal.int_to_zero, stmt.delete_assign, tag = "timeout", reason = "The sparse year search stalled on empty words.")]
                index += 4;
            }
            index += 1;
            // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Recorded timeout when successor search never loads the next year-mask word.")]
            bits = *self.bits.get(index)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Years;
    use std::{cell::Cell, format, thread_local, vec};

    thread_local! {
        static INSERTS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn record_insert() {
        INSERTS.set(INSERTS.get() + 1);
    }

    #[test]
    fn repeated_wildcards_write_year_words_instead_of_individual_bits() {
        use crate::cron::{Dialect, ParseError, Schedule};
        let field = vec!["*"; 2_000].join(",");
        INSERTS.set(0);
        let schedule = Schedule::parse(format!("0 0 0 1 1 ? {field}"), Dialect::Quartz)
            .expect("wildcard year list");
        assert!(
            schedule.matches(crate::core::CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date"))
        );
        assert!((super::WORDS..=2_000 * super::WORDS).contains(&INSERTS.get()));
        INSERTS.set(0);
        let error =
            Schedule::parse(" ".repeat(65_537), Dialect::Vixie).expect_err("overlong expression");
        assert_eq!(error.without_location(), ParseError::InputTooLong);
        assert!(format!("{error}").contains("in expression"));
        assert_eq!(INSERTS.get(), 0);
    }

    #[test]
    fn sparse_scans_do_not_jump_over_a_single_nonempty_word() {
        let empty = Years::empty(true);
        assert_eq!(empty.next(0), None);
        assert_eq!(empty.previous(10_000), None);
        for distance in 1..=4 {
            let mut years = Years::empty(true);
            for year in [64, (10 + distance) * 64, 2048] {
                years.insert_range(year, year, 1);
            }
            let middle = i32::try_from((10 + distance) * 64).expect("year");
            assert_eq!(years.next(10 * 64), Some(middle));
            assert_eq!(years.previous(15 * 64), Some(middle));
        }
    }

    #[test]
    fn year_masks_reject_outside_domain_and_search_across_words() {
        let years = Years::all();
        assert!(!years.contains(-1));
        assert!(!years.contains(0));
        assert!(!years.contains(10_000));
        assert_eq!(years.next(-1), None);
        assert_eq!(years.next(0), Some(1));
        assert_eq!(years.next(63), Some(63));
        assert_eq!(years.next(64), Some(64));
        assert_eq!(years.next(9999), Some(9999));
        assert_eq!(years.next(10_000), None);
    }

    #[test]
    fn sparse_year_masks_agree_with_sorted_successors() {
        let selected = [1_i32, 63, 64, 129, 4095, 4096, 9999];
        let mut years = Years::empty(true);
        for year in selected {
            let index = usize::try_from(year).expect("positive year");
            years.insert_range(index, index, 2);
        }
        for query in -1..=10_001 {
            assert_eq!(years.contains(query), selected.contains(&query), "{query}");
            assert_eq!(
                years.next(query),
                if query < 0 {
                    None
                } else {
                    selected.iter().copied().find(|year| *year >= query)
                },
                "{query}",
            );
            assert_eq!(
                years.previous(query),
                selected.iter().copied().rev().find(|year| *year <= query),
                "{query}"
            );
        }
        for query in [i32::MIN, i32::MAX] {
            assert!(!years.contains(query));
            assert_eq!(years.next(query), None);
        }
    }
}

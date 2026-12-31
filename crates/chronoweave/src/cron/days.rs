use super::field::Field;
use crate::core::{CivilDate, Weekday, days_in_month};
#[cfg(test)]
use tests::record_day_query;
#[cfg(not(test))]
#[inline(always)]
fn record_day_query() {}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(super) enum DayCombination {
    #[default]
    Or,
    And,
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(super) struct Days {
    pub(super) combination: DayCombination,
    pub(super) month: Field,
    pub(super) week: Field,
    pub(super) unspecified_month: bool,
    pub(super) unspecified_week: bool,
    pub(super) last_offsets: u32,
    pub(super) nearest: u32,
    pub(super) last_weekday: bool,
    pub(super) last_week: u8,
    pub(super) nth_week: [u8; 7],
}

fn sunday_index(date: CivilDate) -> u8 {
    match date.weekday() {
        Weekday::Sunday => 0,
        Weekday::Monday => 1,
        Weekday::Tuesday => 2,
        Weekday::Wednesday => 3,
        Weekday::Thursday => 4,
        Weekday::Friday => 5,
        Weekday::Saturday => 6,
    }
}

fn nearest_weekday(date: CivilDate, target: u8) -> Option<u8> {
    let length = days_in_month(date.year(), date.month());
    let target_date = CivilDate::new(date.year(), date.month(), target).ok()?;
    Some(match target_date.weekday() {
        Weekday::Saturday if target == 1 => 3,
        Weekday::Saturday => target - 1,
        Weekday::Sunday if target == length => target - 2,
        Weekday::Sunday => target + 1,
        _ => target,
    })
}

impl Days {
    // #[gamma::skip(fn_value.zero, tag = "timeout", reason = "A zero weekday step stalled the calendar search.")]
    pub(super) fn weekday_step(self, date: CivilDate) -> i64 {
        if self.week.bits != 0
            && (self.unspecified_month
                || self.month.wildcard
                || self.combination == DayCombination::And)
            && self.last_week == 0
            && self.nth_week == [0; 7]
        {
            let weeks = self.week.bits | (self.week.bits << 7);
            let following = weeks >> (sunday_index(date) + 1);
            // #[gamma::skip(arith.add_to_mul, expr.decrement, literal.int_decrement, return_value.default, tag = "timeout", reason = "A zero weekday step stalled the calendar search.")]
            return 1 + i64::from(following.trailing_zeros());
        }
        // #[gamma::skip(literal.int_decrement, tag = "timeout", reason = "A zero weekday step stalled the calendar search.")]
        1
    }

    pub(super) const fn month_only(self) -> bool {
        self.unspecified_week
            || (!self.unspecified_month
                && self.week.bits == 0x7f
                && (self.month.wildcard || self.week.wildcard))
    }

    fn month_days(self, date: CivilDate) -> u64 {
        let length = days_in_month(date.year(), date.month());
        let mut bits = self.month.bits
            & ((1_u64 << (length + 1)) -
            // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Subtracting two instead of one clears only day zero, which validated day masks never contain.")]
            1);
        let mut offsets = self.last_offsets & ((1_u32 << length) - 1);
        while offsets != 0 {
            bits |= 1 << (u32::from(length) - offsets.trailing_zeros());
            // #[gamma::skip(arith.sub_to_add, arith.sub_to_div, assign.and_to_or, literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "Recorded timeout when the last-day-offset loop fails to clear its next bit.")]
            offsets &= offsets - 1;
        }
        if self.last_weekday
            && let Some(day) = nearest_weekday(date, length)
        {
            bits |= 1 << day;
        }
        let mut targets = self.nearest;
        while targets != 0 {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "A u32 trailing-zero count is at most 32 and always fits in u8."
            )]
            let target = targets.trailing_zeros() as u8;
            // #[gamma::skip(assign.and_to_or, literal.int_decrement, literal.int_increment, shift.shl_to_shr, stmt.delete_assign, unary.remove_not, tag = "timeout", reason = "Recorded timeout when nearest-weekday iteration fails to clear its selected target.")]
            targets &= !(1 << target);
            if let Some(day) = nearest_weekday(date, target) {
                bits |= 1 << day;
            }
        }
        bits
    }

    pub(super) fn next_month_day(self, date: CivilDate) -> Option<u8> {
        // #[gamma::skip(shift.shl_to_shr, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
        let bits = self.month_days(date) & (u64::MAX << date.day());
        if bits == 0 {
            None
        } else {
            u8::try_from(bits.trailing_zeros()).ok()
        }
    }

    pub(super) fn previous_month_day(self, date: CivilDate) -> Option<u8> {
        let bits = self.month_days(date) & (u64::MAX >> (63 - date.day()));
        if bits == 0 {
            None
        } else {
            u8::try_from(bits.ilog2()).ok()
        }
    }

    #[inline]
    pub(super) fn matches(&self, date: CivilDate) -> bool {
        record_day_query();
        let day = date.day();
        // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "The selector path also accepts a matching month-only day.")]
        if self.month_only() && self.month.contains(day) {
            return true;
        }
        self.matches_selectors(date)
    }

    fn matches_selectors(&self, date: CivilDate) -> bool {
        let day = date.day();
        let length = days_in_month(date.year(), date.month());
        let mut dom = self.month.contains(day) || self.last_offsets & (1 << (length - day)) != 0;
        if self.last_weekday {
            dom |= nearest_weekday(date, length) == Some(day);
        }
        let mut targets = self.nearest;
        while targets != 0 {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "A u32 trailing-zero count is at most 32 and always fits in u8."
            )]
            let target = targets.trailing_zeros() as u8;
            // #[gamma::skip(assign.and_to_or, literal.int_decrement, literal.int_increment, shift.shl_to_shr, stmt.delete_assign, unary.remove_not, tag = "timeout", reason = "Recorded timeout when day matching fails to clear its selected nearest-weekday target.")]
            targets &= !(1 << target);
            dom |= nearest_weekday(date, target) == Some(day);
        }
        if self.month_only() {
            return dom;
        }
        let weekday = sunday_index(date);
        let dow = self.week.contains(weekday)
            || (self.last_week & (1 << weekday) != 0 && day + 7 > length)
            || self.nth_week[usize::from(weekday)] & (1 << ((day - 1) / 7)) != 0;
        if self.unspecified_month {
            dow
        } else if self.combination == DayCombination::Or
            && !self.month.wildcard
            && !self.week.wildcard
        {
            dom || dow
        } else {
            dom && dow
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use ::core::cell::Cell;
    use std::thread_local;
    thread_local! {
        static DAY_QUERIES: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn record_day_query() {
        DAY_QUERIES.set(DAY_QUERIES.get() + 1);
    }

    pub(in crate::cron) fn reset_day_queries() {
        DAY_QUERIES.set(0);
    }

    pub(in crate::cron) fn day_queries() -> usize {
        DAY_QUERIES.get()
    }
    use super::super::field::Field;
    use super::{Days, nearest_weekday};
    use crate::core::CivilDate;

    #[test]
    fn weekday_steps_skip_only_days_ruled_out_by_every_selector() {
        let sunday = CivilDate::new(2024, 1, 7).expect("Sunday");
        for weekday in 0..7 {
            let base = Days {
                week: Field::single(weekday),
                ..Days::default()
            };
            let wildcard = Field {
                bits: 0xffff_fffe,
                wildcard: true,
            };
            for start in 0..7 {
                let date = sunday.checked_add_days(start).expect("date");
                let distance = (i64::from(weekday) - start - 1).rem_euclid(7) + 1;
                for days in [
                    Days {
                        unspecified_month: true,
                        ..base
                    },
                    Days {
                        month: wildcard,
                        ..base
                    },
                    Days {
                        combination: super::DayCombination::And,
                        ..base
                    },
                ] {
                    assert_eq!(days.weekday_step(date), distance);
                }
                for days in [
                    Days {
                        month: Field::single(10),
                        ..base
                    },
                    Days {
                        month: wildcard,
                        last_week: 1,
                        ..base
                    },
                    Days {
                        month: wildcard,
                        nth_week: [1; 7],
                        ..base
                    },
                    Days {
                        month: wildcard,
                        ..Days::default()
                    },
                ] {
                    assert_eq!(days.weekday_step(date), 1);
                }
            }
        }
        let days = Days {
            month: Field {
                bits: 0xffff_fffe,
                wildcard: true,
            },
            unspecified_week: true,
            ..Days::default()
        };
        assert!(days.matches_selectors(sunday));
    }

    #[test]
    fn nearest_weekday_handles_month_edges_and_invalid_targets() {
        let june = CivilDate::new(2024, 6, 1).expect("Saturday");
        for (target, expected) in [(0, None), (1, Some(3)), (30, Some(28)), (31, None)] {
            assert_eq!(nearest_weekday(june, target), expected, "{target}");
        }
        assert_eq!(nearest_weekday(june, u8::MAX), None);
    }

    #[test]
    fn month_day_successors_agree_with_individual_matches_in_short_and_long_months() {
        for days in [
            Days {
                month: Field::single(29),
                ..Days::default()
            },
            Days {
                month: Field::single(31),
                ..Days::default()
            },
            Days {
                last_offsets: 1,
                ..Days::default()
            },
            Days {
                last_offsets: 5,
                ..Days::default()
            },
            Days {
                last_offsets: (1 << 28) | (1 << 30),
                ..Days::default()
            },
            Days {
                last_weekday: true,
                ..Days::default()
            },
            Days {
                nearest: (1 << 1) | (1 << 15) | (1 << 31),
                ..Days::default()
            },
        ] {
            let days = Days {
                unspecified_week: true,
                ..days
            };
            for year in [1900, 2000, 2023, 2024, 2100] {
                for month in 1..=12 {
                    let length = crate::core::days_in_month(year, month);
                    for day in 1..=length {
                        let date = CivilDate::new(year, month, day).expect("valid date");
                        let expected = (day..=length).find(|candidate| {
                            days.matches(
                                CivilDate::new(year, month, *candidate).expect("valid date"),
                            )
                        });
                        assert_eq!(days.next_month_day(date), expected, "{days:?}/{date}");
                        let previous = (1..=day).rev().find(|candidate| {
                            days.matches(
                                CivilDate::new(year, month, *candidate).expect("valid date"),
                            )
                        });
                        assert_eq!(days.previous_month_day(date), previous, "{days:?}/{date}");
                    }
                }
            }
        }
    }
}

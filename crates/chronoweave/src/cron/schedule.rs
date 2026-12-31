#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
#[cfg(test)]
use tests::{record_calendar_visit, record_civil_query, record_day_rebuild};

#[cfg(not(test))]
#[inline(always)]
fn record_civil_query() {}

#[cfg(not(test))]
#[inline(always)]
fn record_calendar_visit() {}

#[cfg(not(test))]
#[inline(always)]
fn record_day_rebuild() {}

use super::{
    Description, Dialect, ParseError,
    days::Days,
    field::{Field, display_field, separator},
    parser,
    years::Years,
};
use crate::core::{
    CivilDate, CivilDateTime, GREGORIAN_CYCLE_YEARS, GapPolicy, MAX_CIVIL, MIN_CIVIL, Policies,
    ResolveError, TimeZoneResolver, Timestamp, resolve,
};
use ::core::{fmt, iter::FusedIterator};

/// A cron schedule that you can reuse for independent queries.
///
/// `Display` emits a normalized expression accepted by the same dialect.
/// Literal day wildcards remain distinguishable from equivalent numeric lists.
/// Macro aliases normalize to fields, except `@reboot`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Schedule {
    pub(super) dialect: Dialect,
    pub(super) seconds: bool,
    pub(super) reboot: bool,
    pub(super) second: Field,
    pub(super) minute: Field,
    pub(super) hour: Field,
    pub(super) month: Field,
    pub(super) days: Days,
    pub(super) years: Years,
}

impl Schedule {
    /// Parse an expression without allocation.
    ///
    /// Lists, ascending ranges, positive steps, English month/weekday names,
    /// `L`, `L-offset`, `LW`, `nW`, `weekdayL`, and `weekday#n` are supported.
    /// Names and modifier letters are ASCII case-insensitive. A stepped single
    /// value runs from that value to the field maximum. `W` stays in its month.
    ///
    /// Modifiers can appear in lists but cannot have their own ranges or steps.
    /// `?` must occupy an entire day field. Quartz and Cronos clock, month,
    /// and weekday ranges can wrap; steps continue across the wrap.
    ///
    /// # Errors
    /// Returns a [`ParseError`] for malformed input or dialect rule violations.
    pub fn parse(input: impl AsRef<str>, dialect: Dialect) -> Result<Self, ParseError> {
        parser::parse(input.as_ref(), dialect)
    }

    /// Spread Cronos run times with seeded `H` fields.
    ///
    /// Supported forms are `H`, `H(a-b)`, and their `/step` variants.
    /// The same expression and seed produce the same field values.
    /// FNV-1a-64 hashes the seed bytes followed by the normalized field index
    /// (second=0 through year=6).
    /// `H` selects the hash modulo the range width.
    /// `H/step` selects the hash modulo the step, then advances through the range.
    ///
    /// All day-of-month hashes use 1 through 28, including explicit ranges.
    /// Values are fixed during parsing, not chosen again for each occurrence.
    /// Macros and ordinary fields ignore the seed. Year hashes are unsupported.
    ///
    /// Choose a stable job identifier as the seed. Changing it can move every hashed field.
    ///
    /// ```
    /// use chronoweave::cron::{Dialect, Schedule};
    /// let schedule = Schedule::parse_seeded("H H * * *", Dialect::Cronos, b"invoice-job")?;
    /// assert_eq!(schedule, Schedule::parse_seeded("H H * * *", Dialect::Cronos, b"invoice-job")?);
    /// # Ok::<(), chronoweave::cron::ParseError>(())
    /// ```
    ///
    /// # Errors
    /// Returns syntax, bounds, or unsupported-dialect errors.
    pub fn parse_seeded(
        input: impl AsRef<str>,
        dialect: Dialect,
        seed: impl AsRef<[u8]>,
    ) -> Result<Self, ParseError> {
        parser::parse_seeded(input.as_ref(), dialect, Some(seed.as_ref()))
    }

    /// The dialect used to parse and format this schedule.
    #[must_use]
    pub const fn dialect(&self) -> Dialect {
        self.dialect
    }

    /// Whether this is the explicit non-time `@reboot` schedule.
    #[must_use]
    pub const fn is_reboot(&self) -> bool {
        self.reboot
    }

    /// Describe the schedule in English without allocating a string.
    ///
    /// Use [`Self::describe_with`] to supply another language.
    #[must_use]
    pub const fn describe(&self) -> Description<'_> {
        Description::new(self)
    }

    pub(super) fn reboot(dialect: Dialect) -> Self {
        Self {
            dialect,
            seconds:
                // #[gamma::skip(bool_expr.negate, tag = "equivalent", reason = "Startup schedules have no timed precision, and their queries and normalized text ignore this inactive flag.")]
                bool::default(),
            reboot: true,
            second: Field::single(u8::default()),
            minute: Field::single(u8::default()),
            hour: Field::single(u8::default()),
            month: Field::single(
                // #[gamma::skip(literal.int_decrement, literal.int_increment, tag = "equivalent", reason = "Inactive reboot date fields are ignored by every timed query and formatter.")]
                1,
            ),
            days:
                // #[gamma::skip(struct_field.omit, tag = "equivalent", reason = "Startup schedules never consult their inactive numeric day fields in timed queries or normalized text.")]
                Days {
                month: Field::single(
                    // #[gamma::skip(literal.int_decrement, literal.int_increment, tag = "equivalent", reason = "Inactive reboot date fields are ignored by every timed query and formatter.")]
                    1,
                ),
                week: Field::single(u8::default()),
                ..Days::default()
            },
            years: Years::all(),
        }
    }

    /// Whether all fields match a validated local clock reading.
    /// Always false for `@reboot`.
    #[must_use]
    pub fn matches(&self, local: CivilDateTime) -> bool {
        !self.reboot
            && self.years.contains(local.year())
            && self.month.contains(local.month())
            && self.days.matches(local.date())
            && self.hour.contains(local.hour())
            && self.minute.contains(local.minute())
            && self.second.contains(local.second())
    }

    /// Find the first civil match at or after `local`.
    ///
    /// This query searches local clock readings without timezone conversion.
    /// Use [`Self::next_after`] to apply timezone policies.
    /// Returns `None` when no match remains within the supported calendar or for `@reboot`.
    #[must_use]
    #[expect(
        clippy::expect_used,
        clippy::missing_panics_doc,
        reason = "Parsed masks and validated dates guarantee valid year, month, day, and midnight constructors."
    )]
    pub fn next_matching(&self, local: CivilDateTime) -> Option<CivilDateTime> {
        record_civil_query();
        if self.reboot {
            return None;
        }
        if self.matches(local) {
            return Some(local);
        }
        let last_year = if self.years.explicit || self.dialect == Dialect::AwsEventBridge {
            i32::MAX
        } else {
            local.year() + GREGORIAN_CYCLE_YEARS
        };
        let mut date = local.date();
        let month_only = self.days.month_only();
        loop {
            record_calendar_visit();
            let year = self.years.next(date.year())?;
            if year != date.year() {
                date = CivilDate::new(year, 1, 1)
                    .expect("year mask contains only years 1 through 9999");
            }
            let Some(month) = self.month.next(date.month()) else {
                date = CivilDate::new(date.year() + 1, 1, 1).ok()?;
                continue;
            };
            if month != date.month() {
                date = CivilDate::new(date.year(), month, 1)
                    .expect("month mask contains only months 1 through 12");
            }
            // Without a year filter the calendar repeats every 400 years.
            // #[gamma::skip(relational.gt_to_ge, tag = "equivalent", reason = "The first match cannot require repeating the starting year after a complete Gregorian cycle.")]
            if date.year() > last_year
                // #[gamma::skip(logical.and_remove_right, tag = "equivalent", reason = "A match earlier in the repeated year would already have occurred within the cycle.")]
                || (date.year() == last_year
                    // #[gamma::skip(relational.gt_to_ge, tag = "equivalent", reason = "The repeated starting date cannot supply the first match after a complete cycle.")]
                    && (date.month(), date.day()) > (local.month(), local.day()))
            {
                return None;
            }
            if month_only {
                let Some(day) = self.days.next_month_day(date) else {
                    // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Without advancing the month the search retries the same exhausted date indefinitely.")]
                    date = if date.month() == 12 {
                        CivilDate::new(date.year() + 1, 1, 1)
                    } else {
                        CivilDate::new(
                            date.year(),
                            // #[gamma::skip(arith.add_to_mul, literal.int_decrement, tag = "timeout", reason = "The month search stalled on the same month.")]
                            date.month() + 1,
                            1,
                        )
                    }
                    .ok()?;
                    continue;
                };
                if day != date.day() {
                    record_day_rebuild();
                    date = CivilDate::new(date.year(), date.month(), day)
                        .expect("next_month_day limits days to the current month's length");
                }
            }

            if month_only || self.days.matches(date) {
                let floor = if date == local.date() {
                    local
                } else {
                    CivilDateTime::from_date(date, 0, 0, 0)
                        .expect("midnight is valid for every date")
                };
                if let Some(found) = self.clock_at_or_after(floor) {
                    return Some(found);
                }
            }
            // #[gamma::skip(literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "Month-only masks have an empty or full week, both of which already step by one day.")]
            let step = if month_only {
                1
            } else {
                self.days.weekday_step(date)
            };
            // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Calendar search stalled without advancing the date.")]
            date = date.checked_add_days(step)?;
        }
    }

    #[expect(
        clippy::expect_used,
        reason = "Parsed clock masks only contain valid hours, minutes, and seconds."
    )]
    fn clock_at_or_after(&self, floor: CivilDateTime) -> Option<CivilDateTime> {
        let mut hour = self.hour.next(floor.hour())?;
        loop {
            let first_minute = if hour == floor.hour() {
                floor.minute()
            } else {
                0
            };
            let mut minute = self.minute.next(first_minute);
            while let Some(current) = minute {
                // #[gamma::skip(cond.always_false, cond.negate, relational.eq_to_ne, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                let first_second = if hour == floor.hour() && current == floor.minute() {
                    floor.second()
                } else {
                    0
                };
                if let Some(second) = self.second.next(first_second) {
                    return Some(
                        CivilDateTime::from_date(floor.date(), hour, current, second)
                            .expect("clock masks contain only valid times"),
                    );
                }
                // #[gamma::skip(arith.add_to_mul, literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                minute = self.minute.next(current + 1);
            }
            // #[gamma::skip(arith.add_to_mul, literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            hour = self.hour.next(hour + 1)?;
        }
    }

    /// Find the first scheduled UTC instant strictly after `after`.
    ///
    /// The result respects the supplied gap and fold policies.
    /// Shifted occurrences and repeated clock readings remain ordered by their UTC instants.
    /// Use [`Self::cursor`] to request successive instants under the same policies.
    /// Returns `None` when no occurrence remains within the supported calendar or for `@reboot`.
    ///
    /// # Errors
    /// Propagates resolver failures rather than reporting them as exhaustion.
    /// Rejects reversed offset bounds and resolutions outside those bounds.
    #[expect(
        clippy::expect_used,
        clippy::missing_panics_doc,
        reason = "The initial civil timestamp is clamped to MIN_CIVIL and checked against MAX_CIVIL."
    )]
    pub fn next_after<T: TimeZoneResolver + ?Sized>(
        &self,
        after: Timestamp,
        zone: &T,
        policies: Policies,
    ) -> Result<Option<Timestamp>, ResolveError> {
        if self.reboot {
            return Ok(None);
        }
        let (mut min, mut max) = zone.offset_bounds();
        if min > max {
            return Err(ResolveError::InvalidResolution);
        }
        let global = (min, max);
        let mut best: Option<Timestamp> = None;
        if min != max
            && let Some(upper) = self.speculative_upper(after, zone, policies, global)
        {
            let lookback = if policies.gap == GapPolicy::ShiftForward {
                Timestamp(after.0.saturating_sub(i64::from(max) - i64::from(min)))
            } else {
                after
            };
            if let Ok((lower_offset, upper_offset)) = zone.offset_bounds_in(lookback..=upper) {
                if lower_offset > upper_offset || lower_offset < min || upper_offset > max {
                    return Err(ResolveError::InvalidResolution);
                }
                min = lower_offset;
                max = upper_offset;
            }
        }
        // #[gamma::skip(iter.max_to_min, tag = "timeout", reason = "Campaign fda889e470bc timed out after replacing the civil lower clamp with a search from the calendar minimum.")]
        let start = after.0.saturating_add(i64::from(min) + 1).max(MIN_CIVIL);
        if start > MAX_CIVIL {
            return Ok(None);
        }
        let mut floor = CivilDateTime::from_unix_seconds(start)
            .expect("start is within the supported civil timestamp range");
        if global == (0, 0) && zone.guarantees_utc() {
            return Ok(self
                .next_matching(floor)
                .map(|local| Timestamp(local.unix_seconds())));
        }
        while let Some(local) = self.next_matching(floor) {
            let wall = local.unix_seconds();
            if let Some(best) = best
                && i128::from(wall) > i128::from(best.0) + i128::from(max)
            {
                // #[gamma::skip(loop.break_to_continue, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                break;
            }
            let mut found =
                // #[gamma::skip(literal.bool_flip, tag = "equivalent", reason = "Only a certified constant-offset search reads this flag, and its first matching civil candidate necessarily resolves strictly after the query bound.")]
                false;
            for instant in resolve(zone, local, policies)?.into_iter().flatten() {
                let offset = i128::from(wall) - i128::from(instant.0);
                if offset < i128::from(global.0) || offset > i128::from(global.1) {
                    return Err(ResolveError::InvalidResolution);
                }
                if instant > after {
                    found = true;
                    if match best {
                        Some(old) =>
                        // #[gamma::skip(relational.lt_to_le, tag = "equivalent", reason = "Replacing a Timestamp with the same Timestamp changes no query result.")]
                        {
                            instant < old
                        }
                        None => true,
                    } {
                        best = Some(instant);
                    }
                }
            }
            if
            // #[gamma::skip(logical.and_remove_right, tag = "equivalent", reason = "A certified constant-offset interval resolves its first matching civil candidate strictly after the query bound.")]
            min == max && found {
                // #[gamma::skip(loop.break_to_continue, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                break;
            }
            // #[gamma::skip(literal.int_decrement, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            let Some(next) = local.checked_add_seconds(1) else {
                // #[gamma::skip(loop.break_to_continue, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                break;
            };
            // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            floor = next;
        }
        Ok(best)
    }

    fn speculative_upper<T: TimeZoneResolver + ?Sized>(
        &self,
        after: Timestamp,
        zone: &T,
        policies: Policies,
        bounds: (i32, i32),
    ) -> Option<Timestamp> {
        let floor = zone.local_at(after).ok()?.checked_add_seconds(1)?;
        let local = self.next_matching(floor)?;
        let mut best = None;
        for instant in resolve(zone, local, policies).ok()?.into_iter().flatten() {
            let offset = i128::from(local.unix_seconds()) - i128::from(instant.0);
            if instant > after
                && offset >= i128::from(bounds.0)
                && offset <= i128::from(bounds.1)
                && match best {
                    Some(old) =>
                    // #[gamma::skip(relational.lt_to_le, tag = "equivalent", reason = "Replacing a Timestamp with the same Timestamp changes no query result.")]
                    {
                        instant < old
                    }
                    None => true,
                }
            {
                best = Some(instant);
            }
        }
        best
    }

    /// Iterate UTC occurrences strictly after `after`.
    ///
    /// The iterator is fused after exhaustion or its first resolver error.
    pub const fn cursor<'a, T: TimeZoneResolver + ?Sized>(
        &'a self,
        after: Timestamp,
        zone: &'a T,
        policies: Policies,
    ) -> Cursor<'a, T> {
        Cursor {
            schedule: self,
            zone,
            after,
            policies,
            finished: false,
        }
    }
}

/// Iterate over scheduled UTC instants in strictly increasing order.
///
/// The cursor borrows the schedule and timezone backend without allocating.
/// It removes duplicate instants and returns timezone errors once, then stops.
pub struct Cursor<'a, T: TimeZoneResolver + ?Sized> {
    schedule: &'a Schedule,
    zone: &'a T,
    after: Timestamp,
    policies: Policies,
    finished: bool,
}

impl<T: TimeZoneResolver + ?Sized> fmt::Debug for Cursor<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cursor")
            .field("schedule", self.schedule)
            .field("after", &self.after)
            .field("policies", &self.policies)
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}

impl<T: TimeZoneResolver + ?Sized> Iterator for Cursor<'_, T> {
    type Item = Result<Timestamp, ResolveError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        match self
            .schedule
            .next_after(self.after, self.zone, self.policies)
        {
            Ok(Some(instant)) => {
                self.after = instant;
                Some(Ok(instant))
            }
            Ok(None) => {
                self.finished = true;
                None
            }
            Err(error) => {
                self.finished = true;
                Some(Err(error))
            }
        }
    }
}

impl<T: TimeZoneResolver + ?Sized> FusedIterator for Cursor<'_, T> {}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.reboot {
            return f.write_str("@reboot");
        }
        if self.seconds {
            display_field(f, self.second, 0, 59, 0, &mut true)?;
            f.write_str(" ")?;
        }
        display_field(f, self.minute, 0, 59, 0, &mut true)?;
        f.write_str(" ")?;
        display_field(f, self.hour, 0, 23, 0, &mut true)?;
        f.write_str(" ")?;
        self.display_day_month(f)?;
        f.write_str(" ")?;
        display_field(f, self.month, 1, 12, 0, &mut true)?;
        f.write_str(" ")?;
        self.display_day_week(f)?;
        if self.years.explicit || self.dialect == Dialect::AwsEventBridge {
            f.write_str(" ")?;
            if self.years.explicit {
                let mut first = true;
                let mut year =
                    // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "Validated year masks never contain year zero.")]
                    1;
                if self.years.wildcard {
                    let min = if self.dialect == Dialect::AwsEventBridge {
                        1970
                    } else {
                        1
                    };
                    let max = if self.dialect == Dialect::AwsEventBridge {
                        2199
                    } else {
                        9999
                    };
                    let step = self.years.next(min + 1).map_or(9999, |next| next - min);
                    if (min..=max)
                        .all(|value| self.years.contains(value) == ((value - min) % step == 0))
                    {
                        return write!(f, "*/{step}");
                    }
                    // The anchor preserves wildcard provenance without adding a new year.
                    f.write_str("*/9999")?;
                    first =
                        // #[gamma::skip(assign_value.default, tag = "equivalent", reason = "The default bool value is false.")]
                        false;
                }
                while let Some(start) = self.years.next(year) {
                    let mut end = start;
                    // #[gamma::skip(cond.negate, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                    while self.years.contains(end + 1) {
                        // #[gamma::skip(literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                        // #[gamma::skip(assign.add_to_sub, tag = "outofmem", reason = "written by cargo gamma suppress 2026-12-31")]
                        end += 1;
                    }
                    separator(f, &mut first)?;
                    if start == end {
                        write!(f, "{start}")?;
                    } else {
                        write!(f, "{start}-{end}")?;
                    }
                    // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                    // #[gamma::skip(arith.add_to_mul, arith.add_to_sub, literal.int_decrement, tag = "outofmem", reason = "written by cargo gamma suppress 2026-12-31")]
                    year = end +
                        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "The contiguous-range loop already proves that end plus one is not selected.")]
                        1;
                }
            } else {
                f.write_str("*")?;
            }
        }
        Ok(())
    }
}

impl Schedule {
    fn display_day_month(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.days;
        if days.unspecified_month {
            return f.write_str("?");
        }
        let mut first = true;
        display_field(f, days.month, 1, 31, 0, &mut first)?;
        for offset in 0..=
            // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated last-day offset masks contain only offsets zero through thirty.")]
            30
        {
            if days.last_offsets & (1 << offset) != 0 {
                separator(f, &mut first)?;
                if offset == 0 {
                    f.write_str("L")?;
                } else {
                    write!(f, "L-{offset}")?;
                }
            }
        }
        if days.last_weekday {
            separator(f, &mut first)?;
            f.write_str("LW")?;
        }
        let first_day =
            // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "Validated nearest-weekday masks never contain day zero.")]
            1;
        for day in first_day..=31 {
            if days.nearest & (1 << day) != 0 {
                separator(f, &mut first)?;
                write!(f, "{day}W")?;
            }
        }
        Ok(())
    }

    fn display_day_week(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.days;
        if days.unspecified_week {
            return f.write_str("?");
        }
        let shift = u8::from(!matches!(self.dialect, Dialect::Vixie | Dialect::Cronos));
        let mut first = true;
        display_field(f, days.week, 0, 6, shift, &mut first)?;
        for weekday in 0_u8..=6 {
            if days.last_week & (1 << weekday) != 0 {
                separator(f, &mut first)?;
                write!(f, "{}L", weekday + shift)?;
            }
            for nth in 1..=
                // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated weekday ordinal masks contain only ranks one through five.")]
                5
            {
                if days.nth_week[usize::from(weekday)] & (1 << (nth - 1)) != 0 {
                    separator(f, &mut first)?;
                    write!(f, "{}#{nth}", weekday + shift)?;
                }
            }
        }
        Ok(())
    }
}

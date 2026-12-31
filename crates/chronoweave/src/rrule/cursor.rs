use crate::core::{
    CALENDAR_PERIOD, CivilDate, CivilDateTime, GREGORIAN_CYCLE_YEARS, GapPolicy, LocalResolution,
    MAX_CIVIL, MIN_CIVIL, Policies, ResolveError, TimeZoneResolver, Timestamp, days_in_month,
    is_leap_year, resolve as resolve_with_policies,
};
#[cfg(test)]
use ::core::cell::RefCell;
use ::core::{
    borrow::Borrow,
    fmt,
    iter::{self, FusedIterator},
    ops::{Bound, Deref},
};
#[cfg(test)]
use std::vec::Vec;

use super::rule::{DAY, HOUR, MINUTE, MONTH, MONTHDAY, SECOND, SETPOS, WEEKNO, YEARDAY};
use super::{Error, Frequency, Rule, Until, WorkBudget};
#[cfg(test)]
use ::core::cell::Cell;

#[cfg(test)]
#[path = "cursor_model_tests.rs"]
mod model_tests;

/// The interpretation of DTSTART and of unqualified content-line values.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum TimeDomain {
    /// UTC. Queries do not use the supplied resolver.
    Utc,
    /// Floating local clock readings, resolved with the supplied resolver.
    Floating,
    /// Local clock readings in a caller-bound timezone. UNTIL must be UTC.
    Zoned,
    /// All-day dates, represented at midnight. UNTIL must be a DATE.
    Date,
}

/// An explicit civil DTSTART and its time domain.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Start {
    /// DTSTART, the initial local clock reading and lower bound for rule queries.
    pub local: CivilDateTime,
    /// Interpretation of the civil value.
    pub domain: TimeDomain,
}

impl Start {
    /// Set DTSTART and its time domain.
    ///
    /// DATE values must be midnight. Set and cursor construction enforce this requirement.
    #[must_use]
    pub const fn new(local: CivilDateTime, domain: TimeDomain) -> Self {
        Self { local, domain }
    }
}

/// One resolved recurrence occurrence.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Occurrence {
    /// The generated civil value.
    pub local: CivilDateTime,
    /// Its UTC instant under the supplied resolver.
    pub instant: Timestamp,
}

pub(super) fn next_stride(
    rule: &Rule,
    origin: i64,
    stride: i64,
    after: Timestamp,
) -> Option<Timestamp> {
    // #[gamma::skip(relational.ge_to_gt, tag = "equivalent", reason = "At MAX_CIVIL the strictly later stride is rejected by the upper bound below.")]
    if after.0 >= MAX_CIVIL {
        return None;
    }
    // One extra u32-week stride beyond the supported calendar still fits i64.
    let rank = if after.0 < origin {
        0
    } else {
        (after.0 - origin) / stride + 1
    };
    let next = origin + rank * stride;
    if next > MAX_CIVIL
        || rule.count.is_some_and(|count| rank >= i64::from(count))
        || matches!(rule.until, Some(Until::Utc(end)) if next > end.0)
    {
        return None;
    }
    Some(Timestamp(next))
}

pub(super) fn utc_occurrence(instant: Timestamp) -> Occurrence {
    Occurrence {
        local: CivilDateTime::from_unix_seconds(instant.0).expect("UTC instant in calendar"),
        instant,
    }
}

impl Rule {
    pub(super) fn utc_stride(&self) -> Option<i64> {
        if self.has(SECOND | MINUTE | HOUR | DAY | MONTHDAY | YEARDAY | WEEKNO | MONTH | SETPOS)
            || !matches!(self.until, None | Some(Until::Utc(_)))
        {
            return None;
        }
        let seconds = match self.frequency {
            Frequency::Secondly => 1,
            Frequency::Minutely => 60,
            Frequency::Hourly => 3600,
            Frequency::Daily => 86_400,
            Frequency::Weekly => 604_800,
            Frequency::Monthly | Frequency::Yearly => return None,
        };
        Some(i64::from(self.interval) * seconds)
    }

    /// Test whether a civil value belongs to this rule's resolved sequence.
    ///
    /// This query applies COUNT, UNTIL, full-period BYSETPOS, and RFC timezone policies.
    /// Rules without COUNT seek directly near the target and do not resolve skipped history.
    /// COUNT rules retain historical errors and replay unless a simple UTC rule admits direct counting.
    /// A generated gap does not match. An explicit matching DTSTART uses the
    /// pre-gap offset and counts once. Equal resolved instants represent one
    /// occurrence, even if a resolver maps different civil values to that instant.
    ///
    /// # Errors
    /// Returns the same domain and timezone errors as `cursor`.
    pub fn matches<Z: TimeZoneResolver + ?Sized>(
        &self,
        start: Start,
        local: CivilDateTime,
        zone: &Z,
    ) -> Result<bool, Error> {
        let mut cursor = self.cursor(start, zone)?;
        if local < start.local {
            return Ok(false);
        }
        let Some(target) = resolve_rule_local(start, zone, local, cursor.engine.bounds)? else {
            return Ok(false);
        };
        if
        // #[gamma::skip(cond.always_true, tag = "equivalent", reason = "Seeking is a no-op for unsupported counted rules, and supported counted UTC rules preserve their rank and COUNT before matching.")]
        self.count.is_none() {
            cursor.seek(Timestamp(target.instant.0.saturating_sub(1)));
        }
        for occurrence in cursor {
            let occurrence = occurrence?;
            if occurrence.instant >= target.instant {
                return Ok(occurrence.instant == target.instant);
            }
        }
        Ok(false)
    }

    /// Iterate over rule occurrences using RFC gap-skip and earlier-fold behavior.
    ///
    /// COUNT counts valid instants before a recurrence set removes duplicates and exclusions.
    /// A nonmatching DTSTART is a lower bound.
    /// Use a recurrence set to include it explicitly.
    ///
    /// # Errors
    /// Returns an error for inconsistent DTSTART/UNTIL domains, invalid DATE
    /// starts, or inconsistent timezone offset bounds.
    #[expect(
        clippy::inline_always,
        reason = "Build the large owned rule directly in the caller's cursor, avoiding intermediate copies."
    )]
    #[inline(always)]
    pub fn cursor<'a, Z: TimeZoneResolver + ?Sized>(
        &self,
        start: Start,
        zone: &'a Z,
    ) -> Result<Cursor<'a, Z>, Error> {
        Cursor::new(self, start, zone)
    }

    pub(super) fn validate_domain(&self, start: Start) -> Result<(), Error> {
        validate_start(start)?;
        if let Some(until) = self.until {
            let valid = matches!(
                (start.domain, until),
                (TimeDomain::Utc | TimeDomain::Zoned, Until::Utc(_))
                    | (TimeDomain::Floating, Until::Local(_))
                    | (TimeDomain::Date, Until::Date(_))
            );
            if !valid {
                return Err(Error::DomainMismatch);
            }
        }
        if start.domain == TimeDomain::Date && self.frequency < Frequency::Daily {
            return Err(Error::InvalidCombination);
        }
        Ok(())
    }

    /// Construct a cursor that stops with [`Error::WorkLimit`] when `budget` is exhausted.
    ///
    /// # Errors
    /// Returns the same construction errors as [`Self::cursor`].
    pub fn cursor_with_work_budget<'a, Z: TimeZoneResolver + ?Sized>(
        &self,
        start: Start,
        zone: &'a Z,
        budget: &'a WorkBudget,
    ) -> Result<Cursor<'a, Z>, Error> {
        Ok(self.cursor(start, zone)?.with_work_budget(budget))
    }
}

pub(super) fn validate_start(start: Start) -> Result<(), Error> {
    if start.domain == TimeDomain::Date
        && (start.local.hour() != 0 || start.local.minute() != 0 || start.local.second() != 0)
    {
        return Err(Error::DomainMismatch);
    }
    Ok(())
}

pub(super) fn bounds<Z: TimeZoneResolver + ?Sized>(
    start: Start,
    zone: &Z,
) -> Result<(i32, i32), Error> {
    let b = if start.domain == TimeDomain::Utc {
        (
            0,
            // #[gamma::skip(literal.int_increment, tag = "timeout", reason = "Recorded timeout after turning UTC's fixed offset into a variable-offset rescan window.")]
            0,
        )
    } else {
        zone.offset_bounds()
    };
    if b.0 > b.1 {
        return Err(Error::TimeZone(ResolveError::InvalidResolution));
    }
    Ok(b)
}

fn resolve_rule_local<Z: TimeZoneResolver + ?Sized>(
    start: Start,
    zone: &Z,
    local: CivilDateTime,
    b: (i32, i32),
) -> Result<Option<Occurrence>, Error> {
    if start.domain == TimeDomain::Utc {
        return Ok(Some(Occurrence {
            local,
            instant: Timestamp(local.unix_seconds()),
        }));
    }
    let resolved = zone.resolve(local)?;
    let instant = match resolved {
        LocalResolution::Unique(t) => t,
        LocalResolution::Fold { earlier, later } => {
            if earlier >= later {
                return Err(Error::TimeZone(ResolveError::InvalidResolution));
            }
            earlier
        }
        LocalResolution::Gap { before, after } => {
            if
            // #[gamma::skip(cond.always_false, tag = "timeout", reason = "Recorded timeout after bypassing malformed generated-gap boundary validation.")]
            before.checked_add(1) != Some(after) {
                return Err(Error::TimeZone(ResolveError::InvalidResolution));
            }
            if local != start.local {
                return Ok(None);
            }
            // DTSTART is an explicit DATE-TIME, not a generated gap occurrence.
            let resolved = resolve_with_policies(
                zone,
                local,
                Policies {
                    gap: GapPolicy::ShiftForward,
                    ..Policies::default()
                },
            )?[0];
            // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Successful ShiftForward with Earlier always returns a first instant; the helper reports all failures as errors.")]
            resolved.ok_or(Error::TimeZone(ResolveError::InvalidResolution))?
        }
    };
    let offset = local
        .unix_seconds()
        .checked_sub(instant.0)
        .ok_or(Error::TimeZone(ResolveError::InvalidResolution))?;
    if offset < i64::from(b.0) || offset > i64::from(b.1) {
        return Err(Error::TimeZone(ResolveError::InvalidResolution));
    }
    Ok(Some(Occurrence { local, instant }))
}

/// Iterate over rule occurrences in strictly increasing UTC order.
///
/// The cursor returns an error once, then stops.
/// Iteration does not allocate.
/// Conservative timezone offset bounds can make queries slower, but do not change the results.
pub struct Cursor<'a, Z: TimeZoneResolver + ?Sized, R = Rule> {
    engine: Engine<'a, Z, R>,
    emitted: u32,
    last: Option<Timestamp>,
    done: bool,
}

impl<Z: TimeZoneResolver + ?Sized, R> fmt::Debug for Cursor<'_, Z, R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cursor")
            .field("emitted", &self.emitted)
            .field("last", &self.last)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

impl<Z: TimeZoneResolver + ?Sized, R: Borrow<Rule> + Copy> Iterator for Cursor<'_, Z, R> {
    type Item = Result<Occurrence, Error>;

    #[expect(
        clippy::inline_always,
        reason = "Keep the exhausted-cursor check outside the call to next_ordered."
    )]
    #[inline(always)]
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let result = self.next_ordered();
        match result {
            Ok(Some(occurrence)) => {
                self.emitted = self.emitted.saturating_add(1);
                self.done = self.engine.rule.count == Some(self.emitted);
                self.last = Some(occurrence.instant);
                Some(Ok(occurrence))
            }
            Ok(None) => {
                self.done = true;
                None
            }
            Err(error) => {
                self.done = true;
                Some(Err(error))
            }
        }
    }
}

impl<Z: TimeZoneResolver + ?Sized, R: Borrow<Rule> + Copy> FusedIterator for Cursor<'_, Z, R> {}

impl<'a, Z: TimeZoneResolver + ?Sized, R: Borrow<Rule> + Copy> Cursor<'a, Z, R> {
    #[expect(
        clippy::inline_always,
        reason = "Avoid intermediate copies of the owned rule and engine."
    )]
    #[inline(always)]
    pub(super) fn new(rule: &R, start: Start, zone: &'a Z) -> Result<Self, Error> {
        rule.borrow().validate_domain(start)?;
        let bounds = bounds(start, zone)?;
        Ok(Self::from_validated(rule, start, zone, bounds))
    }

    #[expect(
        clippy::inline_always,
        reason = "Initialize the engine directly in the destination cursor."
    )]
    #[inline(always)]
    pub(super) fn from_validated(rule: &R, start: Start, zone: &'a Z, bounds: (i32, i32)) -> Self {
        let engine = Engine::new(rule, start, zone, bounds);
        Self {
            done: engine.period.is_none(),
            engine,
            emitted: 0,
            last: None,
        }
    }

    /// Apply a shared work budget before iteration.
    #[must_use]
    pub fn with_work_budget(mut self, budget: &'a WorkBudget) -> Self {
        self.set_work_budget(budget);
        self
    }

    pub(super) fn set_work_budget(&mut self, budget: &'a WorkBudget) {
        // Direct rank jumps in a gap-free period don't maintain a separate
        // valid rank. Resume the budgeted scan at the same position.
        // #[gamma::skip(logical.and_remove_left, tag = "equivalent", reason = "If already budgeted, gap-free valid ranks advance with civil ranks or are unused for fixed bounds.")]
        if self.engine.budget.is_none() && self.engine.valid_total == self.engine.total {
            self.engine.valid_rank = self.engine.rank;
        }
        self.engine.budget = Some(budget);
    }

    pub(super) fn set_upper_bound(&mut self, upper: Bound<Timestamp>) {
        self.engine.upper = upper;
    }

    pub(super) fn seek(&mut self, after: Timestamp) {
        if self.engine.rule.count.is_some() {
            if self.engine.start.domain == TimeDomain::Utc
                && let Some(stride) = self.engine.rule.utc_stride()
            {
                let skipped = after
                    .0
                    .saturating_sub(self.engine.start.local.unix_seconds())
                    .div_euclid(stride)
                    .saturating_add(1)
                    .max(0);
                self.emitted = u32::try_from(skipped).unwrap_or(u32::MAX).min(
                    self.engine.rule.count.unwrap_or(
                        // #[gamma::skip(expr.decrement, tag = "equivalent", reason = "This branch requires count.is_some, so its None fallback is unreachable.")]
                        u32::MAX,
                    ),
                );
                self.done = self.engine.rule.count == Some(self.emitted);
                self.engine.period = self.engine.period.and_then(|period| {
                    skipped
                        .checked_mul(stride)
                        .and_then(|delta| period.checked_add_seconds(delta))
                });
                // #[gamma::skip(stmt.delete_assign, tag = "equivalent", reason = "The counted UTC rank calculation already advances to the first occurrence strictly after this bound.")]
                self.last =
                    // #[gamma::skip(option.some_to_none, tag = "equivalent", reason = "The counted UTC rank calculation already advances to the first occurrence strictly after this bound.")]
                    Some(after);
            }
            return;
        }
        let floor = after
            .0
            .saturating_add(i64::from(self.engine.bounds.0))
            .saturating_add(1)
            .max(MIN_CIVIL);
        if floor > MAX_CIVIL {
            self.engine.period = None;
        } else if let Some(period) = self.engine.period
            &&
                // #[gamma::skip(relational.gt_to_ge, tag = "equivalent", reason = "At equality, aligning the existing period recomputes that same period.")]
                floor > period.unix_seconds()
            && let Ok(local) = CivilDateTime::from_unix_seconds(floor)
        {
            let interval = i64::from(self.engine.rule.interval);
            self.engine.period = if matches!(
                self.engine.rule.frequency,
                Frequency::Yearly | Frequency::Monthly
            ) {
                let first = i64::from(period.year() - 1) * 12 + i64::from(period.month() - 1);
                let target = i64::from(local.year() - 1) * 12 + i64::from(local.month() - 1);
                let stride = interval
                    * if self.engine.rule.frequency == Frequency::Yearly {
                        12
                    } else {
                        1
                    };
                let month = first + (target - first) / stride * stride;
                // Alignment lies between the validated first and target months.
                let year = i32::try_from(month / 12 + 1).expect("calendar year fits i32");
                let month = u8::try_from(month % 12 + 1).expect("calendar month fits u8");
                Some(CivilDateTime::new(year, month, 1, 0, 0, 0).expect("aligned month is bounded"))
            } else {
                let unit = match self.engine.rule.frequency {
                    Frequency::Secondly => 1,
                    Frequency::Minutely => 60,
                    Frequency::Hourly => 3600,
                    Frequency::Daily => 86_400,
                    _ => 604_800,
                };
                let stride = interval * unit;
                period.checked_add_seconds((floor - period.unix_seconds()) / stride * stride)
            };
        }
        self.last = Some(after);
    }
    fn next_fixed(&mut self) -> Result<Option<Occurrence>, Error> {
        while let Some(local) = self.engine.next_local()? {
            let lower = local.unix_seconds() - i64::from(self.engine.bounds.1);
            if let Some(Until::Utc(until)) = self.engine.rule.until
                && lower > until.0
            {
                return Ok(None);
            }
            self.engine.charge()?;
            if
            // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "UTC resolution constructs the same instant without consulting the resolver.")]
            self.engine.start.domain == TimeDomain::Utc {
                let instant = Timestamp(lower);
                if self.last.is_none_or(|last| instant > last) {
                    return Ok(Some(Occurrence { local, instant }));
                }
                // #[gamma::skip(loop.delete_continue, tag = "equivalent", reason = "UTC resolution constructs the same instant without consulting the resolver.")]
                continue;
            }
            if let Some(occurrence) = resolve_rule_local(
                self.engine.start,
                self.engine.zone,
                local,
                self.engine.bounds,
            )? && self.last.is_none_or(|last| {
                // Fixed bounds force distinct civil readings to produce distinct instants.
                occurrence.instant > last
            }) {
                return Ok(Some(occurrence));
            }
        }
        Ok(None)
    }

    fn narrowed_bounds(&self, start: Timestamp, end: Timestamp) -> Result<(i32, i32), Error> {
        match self.engine.zone.offset_bounds_in(start..=end) {
            Ok(bounds)
                if bounds.0 > bounds.1
                    || bounds.0 < self.engine.bounds.0
                    || bounds.1 > self.engine.bounds.1 =>
            {
                Err(Error::TimeZone(ResolveError::InvalidResolution))
            }
            Ok(bounds) => Ok(bounds),
            Err(_) => Ok(self.engine.bounds),
        }
    }

    fn next_ordered(&mut self) -> Result<Option<Occurrence>, Error> {
        let bounds = self.engine.bounds;
        if bounds.0 == bounds.1 {
            return self.next_fixed();
        }
        let width = i64::from(bounds.1) - i64::from(bounds.0);
        let mut scan_bounds = if let Some(last) = self.last {
            self.narrowed_bounds(
                Timestamp(last.0.saturating_sub(width)),
                Timestamp(last.0.saturating_add(width)),
            )?
        } else {
            bounds
        };
        let mut probe = self.engine.copy();
        let mut candidate = probe.next_local()?;
        // A civil value <= last + min_offset can never resolve after last.
        while let Some(last) = self.last {
            match candidate {
                Some(local)
                    if
                    // #[gamma::skip(match_guard.negate, tag = "timeout", reason = "Recorded timeout when consumed-candidate pruning selects the opposite side of the instant bound.")]
                    local.unix_seconds() <= last.0.saturating_add(i64::from(scan_bounds.0)) =>
                {
                    // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Recorded timeout when the consumed-candidate probe never advances the engine.")]
                    self.engine = probe.copy();
                    // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "The ordered scan stalled on the same candidate.")]
                    candidate = probe.next_local()?;
                }
                _ => {
                    // Budgeted searches charge the original lookahead and rescan separately.
                    if self.engine.budget.is_some() {
                        probe = self.engine.copy();
                        candidate = probe.next_local()?;
                    }
                    // #[gamma::skip(loop.break_to_continue, loop.delete_break, tag = "timeout", reason = "Recorded timeout when the first unresolved candidate restarts the pruning loop.")]
                    break;
                }
            }
        }
        let mut best: Option<Occurrence> = None;
        while let Some(local) = candidate {
            let lower = local.unix_seconds() - i64::from(scan_bounds.1);
            if best.is_some_and(|o| lower > o.instant.0) {
                // #[gamma::skip(loop.break_to_continue, tag = "timeout", reason = "Recorded timeout after scanning beyond a certified best instant instead of returning it.")]
                break;
            }
            if let Some(Until::Utc(until)) = self.engine.rule.until
                && lower > until.0
            {
                // #[gamma::skip(loop.break_to_continue, loop.delete_break, tag = "timeout", reason = "Recorded timeout after scanning periods beyond the inclusive UTC UNTIL bound.")]
                break;
            }
            probe.charge()?;
            if let Some(occurrence) =
                resolve_rule_local(self.engine.start, self.engine.zone, local, bounds)?
                && self.last.is_none_or(|last| occurrence.instant > last)
                && !matches!(self.engine.rule.until, Some(Until::Utc(until)) if occurrence.instant > until)
                &&
            // #[gamma::skip(cond.always_true, relational.lt_to_gt, tag = "timeout", reason = "Recorded timeout when best-instant selection continually follows later candidates.")]
            best.is_none_or(|old| occurrence.instant < old.instant)
            {
                best = Some(occurrence);
                scan_bounds.1 = self
                    .narrowed_bounds(
                        Timestamp(occurrence.instant.0.saturating_sub(width)),
                        occurrence.instant,
                    )?
                    .1;
            }
            // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "The ordered scan stalled on the same candidate.")]
            candidate = probe.next_local()?;
        }
        Ok(best)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Grid {
    hours: u64,
    minutes: u64,
    seconds: u64,
}

impl Grid {
    fn new(rule: &Rule, start: CivilDateTime, period: CivilDateTime) -> Self {
        let hours = time_mask(
            rule,
            HOUR,
            rule.hour,
            start.hour(),
            period.hour(),
            Frequency::Hourly,
        );
        let minutes = time_mask(
            rule,
            MINUTE,
            rule.minute,
            start.minute(),
            period.minute(),
            Frequency::Minutely,
        );
        let seconds = time_mask(
            rule,
            SECOND,
            rule.second,
            start.second(),
            period.second(),
            Frequency::Secondly,
        );
        Self {
            hours,
            minutes,
            seconds,
        }
    }

    fn len(self) -> u32 {
        // #[gamma::skip(arith.mul_to_div, tag = "timeout", reason = "Recorded timeout after replacing the hour-minute Cartesian population with a quotient.")]
        let clocks = self.hours.count_ones() * self.minutes.count_ones();
        clocks * self.seconds.count_ones()
    }

    fn at(self, date: CivilDate, rank: u32) -> Option<CivilDateTime> {
        #[cfg(test)]
        model_tests::record_grid_read();
        // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "The general set-bit lookup returns the same first and last ranks.")]
        if rank == 0 {
            return CivilDateTime::from_date(
                date,
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "A u64 bit index or trailing zero count fits in u8.")]
                self.hours.trailing_zeros().try_into().ok()?,
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "A u64 bit index or trailing zero count fits in u8.")]
                self.minutes.trailing_zeros().try_into().ok()?,
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "A u64 bit index or trailing zero count fits in u8.")]
                self.seconds.trailing_zeros().try_into().ok()?,
            )
            .ok();
        }
        let ns = self.seconds.count_ones();
        let nm = self.minutes.count_ones();
        if ns == 0 || nm == 0 {
            return None;
        }
        // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "Skipping the last-rank shortcut selects the same bits via nth.")]
        if self.hours != 0 && rank == self.hours.count_ones() * nm * ns - 1 {
            return CivilDateTime::from_date(
                date,
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "A u64 bit index or trailing zero count fits in u8.")]
                self.hours.ilog2().try_into().ok()?,
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "A u64 bit index or trailing zero count fits in u8.")]
                self.minutes.ilog2().try_into().ok()?,
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "A u64 bit index or trailing zero count fits in u8.")]
                self.seconds.ilog2().try_into().ok()?,
            )
            .ok();
        }
        CivilDateTime::from_date(
            date,
            nth(self.hours, rank / (ns * nm))?,
            // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Modulo the nonzero minute population always selects an existing minute rank.")]
            nth(self.minutes, rank / ns % nm)?,
            // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Modulo the nonzero second population always selects an existing second rank.")]
            nth(self.seconds, rank % ns)?,
        )
        .ok()
    }
}

fn time_mask(rule: &Rule, field: u16, mask: u64, default: u8, current: u8, unit: Frequency) -> u64 {
    if rule.frequency <= unit {
        if !rule.has(field) || mask & (1 << current) != 0 {
            1 << current
        } else {
            0
        }
    } else if rule.has(field) {
        mask
    } else {
        1 << default
    }
}

fn nth(mut mask: u64, mut n: u32) -> Option<u8> {
    // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "The general set-bit lookup returns the same first and last ranks.")]
    if n == 0 {
        return (mask != 0).then(|| u8::try_from(mask.trailing_zeros()).unwrap_or_default());
    }
    // A mask of consecutive low bits maps each rank directly to its bit index.
    if
    // #[gamma::skip(bitwise.and_to_or, bitwise.and_to_xor, cond.always_false, literal.int_decrement, tag = "equivalent", reason = "Disabling the low-bit shortcut, even for all nonempty masks, leaves the same rank selection in the loop.")]
    mask & mask.wrapping_add(1) ==
        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Consecutive integers cannot share bit zero, so comparing with one always selects the equivalent loop.")]
        0
    {
        return u8::try_from(n).ok().filter(|_| n < mask.trailing_ones());
    }
    while n > 0 && mask != 0 {
        mask &= mask - 1;
        n -= 1;
    }
    if mask == 0 {
        None
    } else {
        u8::try_from(mask.trailing_zeros()).ok()
    }
}

#[cfg(test)]
#[derive(Default)]
struct Work {
    preparations: Cell<u32>,
    candidates: Cell<u32>,
    periods: RefCell<Vec<CivilDateTime>>,
}

// Standalone cursors own their rule; set cursors borrow it from the set.
#[derive(Clone, Copy)]
struct RuleStorage<R>(R);

impl<R: Borrow<Rule>> Deref for RuleStorage<R> {
    type Target = Rule;

    fn deref(&self) -> &Rule {
        self.0.borrow()
    }
}

// Putting the rule first lets the compiler copy it without interleaved padding.
#[repr(C)]
struct Engine<'a, Z: TimeZoneResolver + ?Sized, R = Rule> {
    rule: RuleStorage<R>,
    zone: &'a Z,
    start: Start,
    bounds: (i32, i32),
    dates: [u64; 6],
    first_day: i64,
    grid: Grid,
    total: u32,
    valid_total: u32,
    rank: u32,
    valid_rank: u32,
    elapsed: i64,
    cycle: i64,
    budget: Option<&'a WorkBudget>,
    upper: Bound<Timestamp>,
    period: Option<CivilDateTime>,
    ready: bool,
    #[cfg(test)]
    prepared_periods: u32,
    #[cfg(test)]
    candidate_reads: Cell<u32>,
    #[cfg(test)]
    work: Option<&'a Work>,
}

impl<'a, Z: TimeZoneResolver + ?Sized, R: Borrow<Rule> + Copy> Engine<'a, Z, R> {
    #[expect(
        clippy::inline_always,
        reason = "Construct the engine in place inside the cursor rather than copying the rule twice."
    )]
    #[inline(always)]
    fn new(storage: &R, start: Start, zone: &'a Z, bounds: (i32, i32)) -> Self {
        let rule = storage.borrow();
        let local = start.local;
        let initial_period = match rule.frequency {
            Frequency::Yearly => CivilDateTime::new(local.year(), 1, 1, 0, 0, 0).ok(),
            Frequency::Monthly => CivilDateTime::new(local.year(), local.month(), 1, 0, 0, 0).ok(),
            Frequency::Weekly => {
                let back = (i64::from(local.date().weekday() as u8) - rule.wkst).rem_euclid(7);
                let date = local
                    .date()
                    .checked_add_days(-back)
                    .unwrap_or_else(|| local.date());
                CivilDateTime::from_date(date, 0, 0, 0).ok()
            }
            Frequency::Daily => CivilDateTime::from_date(local.date(), 0, 0, 0).ok(),
            Frequency::Hourly => CivilDateTime::from_date(local.date(), local.hour(), 0, 0).ok(),
            Frequency::Minutely => {
                CivilDateTime::from_date(local.date(), local.hour(), local.minute(), 0).ok()
            }
            Frequency::Secondly => Some(local),
        };
        let mut period = if
        // #[gamma::skip(cond.always_true, tag = "timeout", reason = "Recorded timeout after disabling the initial impossible-residue rejection.")]
        time_residue_possible(rule, local) {
            initial_period
        } else {
            None
        };
        if rule.has(SETPOS) && rule.frequency < Frequency::Daily {
            let lower_times = match rule.frequency {
                Frequency::Secondly => 1,
                Frequency::Minutely => {
                    if rule.has(SECOND) {
                        rule.second.count_ones()
                    } else {
                        1
                    }
                }
                _ => {
                    (if rule.has(MINUTE) {
                        rule.minute.count_ones()
                    } else {
                        1
                    }) * (if rule.has(SECOND) {
                        rule.second.count_ones()
                    } else {
                        1
                    })
                }
            };
            // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "Validated BYSETPOS contains no zero rank, so including zero cannot select an additional position.")]
            let first = 1;
            let last = lower_times.min(
                // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated BYSETPOS contains no rank beyond 366, so testing rank 367 cannot select an additional position.")]
                366,
            );
            if !(first..=last)
                .any(|n| rule.setpos.has(rank_number(n)) || rule.setpos.has(-rank_number(n)))
            {
                // #[gamma::skip(assign_value.default, tag = "equivalent", reason = "The default value of Option<CivilDateTime> is None.")]
                period = None;
            }
        }
        let units = match rule.frequency {
            Frequency::Yearly => i64::from(GREGORIAN_CYCLE_YEARS),
            Frequency::Monthly => i64::from(GREGORIAN_CYCLE_YEARS) * 12,
            Frequency::Weekly => {
                CALENDAR_PERIOD /
                // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "Dividing the Gregorian cycle by 604800 or 604799 yields the same integer quotient, 20871.")]
                604_800
            }
            Frequency::Daily => CALENDAR_PERIOD / 86_400,
            Frequency::Hourly => CALENDAR_PERIOD / 3600,
            Frequency::Minutely => CALENDAR_PERIOD / 60,
            Frequency::Secondly => CALENDAR_PERIOD,
        };
        // #[gamma::skip(cond.always_false, literal.int_decrement, tag = "equivalent", reason = "The gcd of any period length and one is one; intervals are positive.")]
        let cycle = if rule.interval == 1 {
            units
        } else {
            units / gcd(units, i64::from(rule.interval))
        };
        Self {
            rule: RuleStorage(*storage),
            start,
            zone,
            bounds,
            period,
            dates: [u64::default(); 6],
            first_day: i64::default(),
            grid: Grid::default(),
            total: u32::default(),
            valid_total: u32::default(),
            rank: u32::default(),
            valid_rank: u32::default(),
            ready: false,
            elapsed: 0,
            cycle,
            budget: None,
            upper: Bound::Unbounded,
            #[cfg(test)]
            prepared_periods: 0,
            #[cfg(test)]
            candidate_reads: Cell::new(0),
            #[cfg(test)]
            work: None,
        }
    }

    fn copy(&self) -> Self {
        Self {
            rule: self.rule,
            start: self.start,
            zone: self.zone,
            bounds: self.bounds,
            period: self.period,
            dates: self.dates,
            first_day: self.first_day,
            grid: self.grid,
            total: self.total,
            valid_total: self.valid_total,
            rank: self.rank,
            valid_rank: self.valid_rank,
            // #[gamma::skip(bool_expr.negate, tag = "timeout", reason = "Recorded timeout when a copied engine reverses its prepared-state flag.")]
            ready: self.ready,
            elapsed: self.elapsed,
            cycle: self.cycle,
            budget: self.budget,
            upper: self.upper,
            #[cfg(test)]
            prepared_periods: self.prepared_periods,
            #[cfg(test)]
            candidate_reads: self.candidate_reads.clone(),
            #[cfg(test)]
            work: self.work,
        }
    }

    fn next_local(&mut self) -> Result<Option<CivilDateTime>, Error> {
        if self.rule.frequency <= Frequency::Daily
            && !self
                .rule
                .has(SECOND | MINUTE | DAY | MONTHDAY | YEARDAY | MONTH | SETPOS)
            && (self.rule.frequency < Frequency::Daily || !self.rule.has(HOUR))
            && self.budget.is_none()
            && self.rule.until.is_none()
            && self.upper == Bound::Unbounded
        {
            return Ok(self.next_simple());
        }
        loop {
            let Some(period) = self.period else {
                return Ok(None);
            };
            if self.beyond_upper(period) {
                self.period = None;
                return Ok(None);
            }
            if
            // #[gamma::skip(cond.always_true, tag = "timeout", reason = "Recorded timeout when every cursor step discards and rebuilds the current period.")]
            !self.ready {
                self.prepare(period)?;
            }
            while self.rank < self.total {
                // A gap-free prescan proves that valid positions equal civil ranks.
                let direct_ranks = self.bounds.0 == self.bounds.1
                    || (self.budget.is_none() && self.valid_total == self.total);
                if
                // #[gamma::skip(cond.always_false, tag = "timeout", reason = "Recorded timeout after disabling fixed-offset positional rank jumps.")]
                self.rule.has(SETPOS) && direct_ranks {
                    let next = self
                        .rule
                        .setpos
                        .next_rank(self.rank, self.total)
                        .unwrap_or(self.total);
                    self.rank = next;
                    if self.rank == self.total {
                        // #[gamma::skip(loop.break_to_continue, tag = "equivalent", reason = "The rank equals total, so continuing fails the enclosing while condition and advances the same period.")]
                        break;
                    }
                }
                let rank = self.rank;
                // #[gamma::skip(literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "Recorded timeout when candidate enumeration never advances its rank.")]
                self.rank += 1;
                self.charge()?;
                let Some(local) = self.candidate(rank) else {
                    // #[gamma::skip(loop.continue_to_break, tag = "equivalent", reason = "Ranks below total select valid prepared dates and validated clock bits, so candidate cannot be None.")]
                    continue;
                };
                if self.beyond_upper(local) {
                    self.period = None;
                    return Ok(None);
                }
                if self.rule.has(SETPOS) && !direct_ranks {
                    self.charge()?;
                    if resolve_rule_local(self.start, self.zone, local, self.bounds)?.is_none() {
                        continue;
                    }
                    self.valid_rank += 1;
                    if !self
                        .rule
                        .setpos
                        .matches(rank_number(self.valid_rank), rank_number(self.valid_total))
                    {
                        continue;
                    }
                }
                // BYSETPOS is computed on the complete period before this lower bound.
                if local < self.start.local {
                    continue;
                }
                match self.rule.until {
                    Some(Until::Local(end)) if local > end => {
                        self.period = None;
                        return Ok(None);
                    }
                    Some(Until::Date(end)) if local.date() > end => {
                        self.period = None;
                        return Ok(None);
                    }
                    _ => {}
                }
                self.elapsed = 0;
                return Ok(Some(local));
            }
            // #[gamma::skip(stmt.delete_call, tag = "timeout", reason = "Recorded timeout when exhausted periods are never advanced.")]
            self.advance(period);
        }
    }

    // At most one clock reading per period, optionally filtered by hour.
    // Keep period aligned to the frequency for seek and bounded queries.
    fn next_simple(&mut self) -> Option<CivilDateTime> {
        let start = self.start.local;
        loop {
            let period = self.period?;
            let matches = !self.rule.has(HOUR) || self.rule.hour & (1 << period.hour()) != 0;
            self.total = u32::from(matches);
            if matches {
                self.elapsed = 0;
            }
            // #[gamma::skip(stmt.delete_call, tag = "timeout", reason = "Period iteration stopped advancing.")]
            self.advance(period);
            if matches {
                return CivilDateTime::from_date(
                    period.date(),
                    if self.rule.frequency == Frequency::Daily {
                        start.hour()
                    } else {
                        period.hour()
                    },
                    if self.rule.frequency >= Frequency::Hourly {
                        start.minute()
                    } else {
                        period.minute()
                    },
                    if self.rule.frequency >= Frequency::Minutely {
                        start.second()
                    } else {
                        period.second()
                    },
                )
                .ok();
            }
        }
    }

    fn candidate(&self, rank: u32) -> Option<CivilDateTime> {
        #[cfg(test)]
        self.record_candidate();
        // A daily or finer period contains only its own date.
        if self.rule.frequency <= Frequency::Daily {
            // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Candidates are read only while the prepared period exists.")]
            return self.grid.at(self.period?.date(), rank);
        }
        let times = self.grid.len();
        if times == 0 {
            return None;
        }
        if times == 1 && !self.rule.has(HOUR | MINUTE | SECOND) {
            let local = self.start.local;
            return CivilDateTime::from_date(
                self.selected_date(rank)?,
                local.hour(),
                local.minute(),
                local.second(),
            )
            .ok();
        }
        self.grid
            .at(self.selected_date(rank / times)?, rank % times)
    }

    #[cfg(test)]
    fn record_candidate(&self) {
        if let Some(work) = self.work {
            work.candidates.set(work.candidates.get() + 1);
        }
        self.candidate_reads
            .set(self.candidate_reads.get().saturating_add(1));
    }

    fn selected_date(&self, mut date_rank: u32) -> Option<CivilDate> {
        for (word, mask) in self.dates.iter().enumerate() {
            let n = mask.count_ones();
            if date_rank < n {
                // #[gamma::skip(arith.add_to_mul, cond.always_false, literal.int_decrement, tag = "equivalent", reason = "The general rank lookup returns the highest selected bit for the final rank.")]
                let bit = if date_rank + 1 == n {
                    mask.ilog2()
                } else {
                    // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The rank is strictly below the population of this mask.")]
                    u32::from(nth(*mask, date_rank)?)
                };
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Six date-mask word indices fit i64.")]
                let offset = i64::try_from(word).ok()? * 64 + i64::from(bit);
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Candidates are read only while the prepared period exists.")]
                let period = self.period?;
                // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "The month starts on the first day, so day offset and absolute date conversions agree.")]
                if self.rule.frequency == Frequency::Monthly {
                    return CivilDate::new(
                        period.year(),
                        period.month(),
                        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "A monthly offset is at most 30.")]
                        u8::try_from(offset + 1).ok()?,
                    )
                    .ok();
                }
                return CivilDate::from_unix_days(self.first_day + offset).ok();
            }
            date_rank -= n;
        }
        None
    }

    fn prepare(&mut self, period: CivilDateTime) -> Result<(), Error> {
        self.charge()?;
        #[cfg(test)]
        self.record_period(period);
        self.grid = if self.start.domain == TimeDomain::Date {
            // RFC 5545 ignores clock selectors in legacy DATE rules.
            Grid {
                hours: 1,
                minutes: 1,
                seconds: 1,
            }
        } else {
            Grid::new(&self.rule, self.start.local, period)
        };
        if self.rule.frequency <= Frequency::Daily {
            self.charge()?;
            self.total = if date_matches(&self.rule, self.start.local.date(), period, period.date())
            {
                self.grid.len()
            } else {
                0
            };
        } else {
            self.prepare_dates(period)?;
        }
        self.valid_total = self.total;
        // #[gamma::skip(cond.always_true, cond.negate, logical.and_remove_right, logical.and_to_or, relational.ne_to_eq, tag = "timeout", reason = "Recorded timeout: changed pre-count conditions either scan dense fixed-offset periods unnecessarily or miscount skipped candidates and search successive periods without satisfying COUNT.")]
        if self.rule.has(SETPOS) && self.bounds.0 != self.bounds.1 {
            self.count_valid_positions()?;
        }
        self.rank = 0;
        self.valid_rank = 0;
        // #[gamma::skip(literal.bool_flip, stmt.delete_assign, tag = "timeout", reason = "Recorded timeout: leaving the period unready repeatedly prepares it instead of advancing the candidate stream.")]
        self.ready = true;
        Ok(())
    }

    fn prepare_dates(&mut self, period: CivilDateTime) -> Result<(), Error> {
        let (first, end) = period_days(&self.rule, period);
        self.first_day = first;
        self.dates = [0; 6];
        if self.budget.is_none()
            && self.rule.has(MONTHDAY)
            && !self.rule.ordinal
            && !self.rule.has(YEARDAY | WEEKNO)
        {
            let last_month = if self.rule.frequency == Frequency::Yearly {
                // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "The thirteenth iteration has no selected calendar days.")]
                12
            } else {
                period.month()
            };
            let mut offset = 0_usize;
            let mut count = 0;
            for month in period.month()..=last_month {
                let length = days_in_month(period.year(), month);
                if !self.rule.has(MONTH) || self.rule.month & (1 << month) != 0 {
                    let mut mask = self.rule.monthday.ranks(u32::from(length));
                    if self.rule.has(DAY) {
                        let day = first + i64::try_from(offset).expect("offset within year");
                        mask &= aligned_week(self.rule.weekdays, day).wrapping_mul(REPEAT_WEEK);
                    }
                    count += mask.count_ones();
                    // #[gamma::skip(literal.int_decrement, literal.int_increment, tag = "equivalent", reason = "Every common and leap year month starts in the same word for divisors 63, 64 and 65.")]
                    let word = offset / 64;
                    let shift = offset % 64;
                    self.dates[word] |= mask << shift;
                    if
                    // #[gamma::skip(literal.int_decrement, literal.int_increment, relational.gt_to_ge, tag = "equivalent", reason = "No month in a common or leap year ends at bit 64 or 65 of a word.")]
                    shift + usize::from(length) > 64 {
                        self.dates[word + 1] |= mask >> (64 - shift);
                    }
                }
                offset += usize::from(length);
            }
            self.total = count * self.grid.len();
            return Ok(());
        }
        // Partial weeks at the calendar limits and budgeted queries still
        // inspect each day.
        if self.budget.is_none()
            && self.rule.has(DAY)
            && !self.rule.ordinal
            && !self.rule.has(MONTH | MONTHDAY | YEARDAY | WEEKNO)
            && first >= MIN_CIVIL / 86_400
            && end <= MAX_CIVIL / 86_400 + 1
        {
            let mut week = aligned_week(self.rule.weekdays, first);
            let mut remaining = end - first;
            let mut count = 0;
            for word in &mut self.dates {
                // Each 64-day word advances the seven-bit pattern by one weekday.
                *word = week.wrapping_mul(REPEAT_WEEK) & (u64::MAX >> (64 - remaining.min(64)));
                count += word.count_ones();
                remaining -= 64;
                // #[gamma::skip(literal.int_decrement, literal.int_increment, relational.le_to_lt, tag = "equivalent", reason = "Weekly, monthly and yearly lengths never leave zero or one day after subtracting 64.")]
                if remaining <= 0 {
                    break;
                }
                week = (week >> 1) | ((week & 1) << 6);
            }
            self.total = count * self.grid.len();
            return Ok(());
        }
        for day in first..end {
            self.charge()?;
            if self.rule.has(DAY)
                && !self.rule.ordinal
                && self.rule.weekdays & (1 << (day + 3).rem_euclid(7)) == 0
            {
                continue;
            }
            // #[gamma::skip(match_arm.never_matches, tag = "equivalent", reason = "The month starts on the first day, so day offset and absolute date conversions agree.")]
            let date = match self.rule.frequency {
                Frequency::Monthly => u8::try_from(day - first + 1)
                    .ok()
                    .and_then(|day| CivilDate::new(period.year(), period.month(), day).ok()),
                _ => CivilDate::from_unix_days(day).ok(),
            };
            let Some(date) = date else {
                continue;
            };
            if date_matches(&self.rule, self.start.local.date(), period, date) {
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "period_days spans at most 371 days and day is in first..end, so its nonnegative offset fits usize.")]
                let offset = usize::try_from(day - first).map_err(|_error| Error::InvalidRule)?;
                self.dates[offset / 64] |= 1 << (offset % 64);
            }
        }
        self.total = self.dates.iter().map(|m| m.count_ones()).sum::<u32>() * self.grid.len();
        Ok(())
    }

    fn count_valid_positions(&mut self) -> Result<(), Error> {
        // #[gamma::skip(literal.int_increment, stmt.delete_assign, tag = "timeout", reason = "Recorded timeout: a nonzero initial count shifts negative BYSETPOS beyond the valid ranks, so COUNT searches later periods.")]
        self.valid_total = 0;
        if self.total == 0 {
            return Ok(());
        }
        // Nested masks avoid decoding a new date and clock rank for every tick.
        let times = self.grid.len();
        // #[gamma::skip(literal.int_increment, tag = "timeout", reason = "Recorded timeout: omitting the first candidate gives a wrong valid count and can leave no selected rank in successive periods.")]
        for rank in 0..self.total / times {
            let date = if self.rule.frequency <= Frequency::Daily {
                self.period.map(CivilDateTime::date)
            } else {
                self.selected_date(rank)
            };
            let date = date.expect("prepared date rank");
            for hour in bits(self.grid.hours) {
                for minute in bits(self.grid.minutes) {
                    for second in bits(self.grid.seconds) {
                        self.charge()?;
                        #[cfg(test)]
                        self.record_candidate();
                        let local = CivilDateTime::from_date(date, hour, minute, second)
                            .expect("validated clock masks");
                        self.charge()?;
                        // #[gamma::skip(option.is_some_to_is_none, tag = "timeout", reason = "Recorded timeout: counting nonexistent resolutions instead of valid ones prevents positive and negative positions from selecting the expected candidates.")]
                        if resolve_rule_local(self.start, self.zone, local, self.bounds)?.is_some()
                        {
                            // #[gamma::skip(literal.int_decrement, literal.int_increment, stmt.delete_assign, tag = "timeout", reason = "Recorded timeout: a wrong or missing valid-count increment makes negative positions unreachable and repeatedly prepares later periods.")]
                            self.valid_total += 1;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn charge(&self) -> Result<(), Error> {
        self.budget.map_or(Ok(()), WorkBudget::charge)
    }

    fn beyond_upper(&self, local: CivilDateTime) -> bool {
        let earliest = || Timestamp(local.unix_seconds() - i64::from(self.bounds.1));
        match self.upper {
            Bound::Included(upper) => earliest() > upper,
            Bound::Excluded(upper) => earliest() >= upper,
            Bound::Unbounded => false,
        }
    }

    #[cfg(test)]
    fn record_period(&mut self, period: CivilDateTime) {
        if let Some(work) = self.work {
            work.preparations.set(work.preparations.get() + 1);
            let mut periods = work.periods.borrow_mut();
            if !periods.contains(&period) {
                periods.push(period);
            }
        }
        self.prepared_periods = self.prepared_periods.saturating_add(1);
    }

    // #[gamma::skip(fn_value.unit, tag = "timeout", reason = "Period iteration stopped advancing.")]
    fn advance(&mut self, period: CivilDateTime) {
        let step = i64::from(self.rule.interval);
        // #[gamma::skip(literal.int_decrement, tag = "timeout", reason = "Period iteration stopped advancing.")]
        let mut jumps = 1;
        let next_period = match self.rule.frequency {
            Frequency::Yearly | Frequency::Monthly => {
                let months = i64::from(period.year() - 1) * 12
                    + i64::from(period.month() - 1)
                    + step
                        * if self.rule.frequency == Frequency::Yearly {
                            12
                        } else {
                            1
                        };
                i32::try_from(months / 12 + 1).ok().and_then(|year| {
                    u8::try_from(months % 12 + 1)
                        .ok()
                        .and_then(|month| CivilDateTime::new(year, month, 1, 0, 0, 0).ok())
                })
            }
            _ => {
                let unit = match self.rule.frequency {
                    Frequency::Secondly => 1,
                    Frequency::Minutely => 60,
                    Frequency::Hourly => 3600,
                    Frequency::Daily => 86_400,
                    _ => 604_800,
                };
                let delta = step * unit;
                if
                // #[gamma::skip(cond.always_false, tag = "timeout", reason = "Recorded timeout after disabling empty subdaily period skipping.")]
                // #[gamma::skip(relational.lt_to_gt, tag = "timeout", reason = "Impossible subdaily rules timed out without empty-period jumps.")]
                self.rule.frequency < Frequency::Daily && self.total == 0 {
                    let date_ok =
                        date_matches(&self.rule, self.start.local.date(), period, period.date());
                    let floor = if date_ok {
                        next_time_floor(&self.rule, period)
                            .unwrap_or_else(|| (period.date().unix_days() + 1) * 86_400)
                    } else {
                        (period.date().unix_days() + 1) * 86_400
                    };
                    jumps = (floor - period.unix_seconds() + delta - 1) / delta;
                }
                period.checked_add_seconds(delta * jumps)
            }
        };
        // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Period iteration stopped advancing.")]
        self.period = next_period;
        self.elapsed += jumps;
        // Exact Gregorian cycle in period units, with INTERVAL's residue included.
        if self.elapsed > self.cycle {
            self.period = None;
        }
        self.ready = false;
    }
}

const REPEAT_WEEK: u64 = 0x8102_0408_1020_4081;

fn aligned_week(weekdays: u8, first: i64) -> u64 {
    let weekdays = u64::from(weekdays);
    ((weekdays | (weekdays << 7)) >> (first + 3).rem_euclid(7)) & 0x7f
}

// #[gamma::skip(fn_value.one_element, tag = "timeout", reason = "The impossible interval search timed out without residue pruning.")]
fn bits(mut mask: u64) -> impl Iterator<Item = u8> {
    iter::from_fn(move || {
        if mask == 0 {
            return None;
        }
        let bit = mask.trailing_zeros();
        // #[gamma::skip(arith.sub_to_add, arith.sub_to_div, assign.and_to_or, literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "Bit enumeration stalled without clearing the low bit.")]
        mask &= mask - 1;
        u8::try_from(bit).ok()
    })
}

fn next_time_floor(rule: &Rule, period: CivilDateTime) -> Option<i64> {
    let hours = if rule.has(HOUR) {
        rule.hour
    } else {
        (1 << 24) - 1
    };
    let minutes = if rule.frequency <= Frequency::Minutely && rule.has(MINUTE) {
        rule.minute
    } else {
        (1_u64 << 60) - 1
    };
    let seconds = if rule.frequency == Frequency::Secondly && rule.has(SECOND) {
        rule.second
    } else {
        (1_u64 << 60) - 1
    };
    // Carry to the next allowed minute or hour when the lower field is exhausted.
    let midnight = period.date().unix_days() * 86_400;
    let h = period.hour();
    let m = period.minute();
    if hours & (1 << h) != 0 {
        let hour = midnight + i64::from(h) * 3600;
        let later = seconds & (u64::MAX << (period.second() + 1));
        if minutes & (1 << m) != 0 && later != 0 {
            return Some(hour + i64::from(m) * 60 + i64::from(later.trailing_zeros()));
        }
        let later = minutes & (u64::MAX << (m + 1));
        if later != 0 {
            let minute = hour + i64::from(later.trailing_zeros()) * 60;
            // #[gamma::skip(arith.add_to_sub, tag = "timeout", reason = "Subtracting seconds from the next minute stalled clock advancement.")]
            return Some(minute + i64::from(seconds.trailing_zeros()));
        }
    }
    let later = hours & (u64::MAX << (h + 1));
    (later != 0).then(|| {
        let hour = midnight + i64::from(later.trailing_zeros()) * 3600;
        // #[gamma::skip(arith.add_to_sub, tag = "timeout", reason = "Subtracting minutes from the next hour stalled clock advancement.")]
        let minute = hour + i64::from(minutes.trailing_zeros()) * 60;
        minute + i64::from(seconds.trailing_zeros())
    })
}

// #[gamma::skip(fn_value.bool_true, tag = "timeout", reason = "Recorded timeout after disabling impossible subdaily interval pruning.")]
#[inline]
fn time_residue_possible(rule: &Rule, start: CivilDateTime) -> bool {
    // #[gamma::skip(cond.always_false, literal.int_decrement, logical.or_remove_left, logical.or_remove_right, logical.or_to_and, tag = "equivalent", reason = "With no clock filter or unit interval a reachable clock always exists; the ordinary check agrees.")]
    if !rule.has(HOUR | MINUTE | SECOND) || rule.interval == 1 {
        return true;
    }
    let unit = match rule.frequency {
        Frequency::Secondly => 1,
        Frequency::Minutely => 60,
        Frequency::Hourly => 3600,
        _ => return true,
    };
    // The anchor itself certifies a reachable residue. Fields below the
    // frequency expand the period rather than filtering the anchor.
    if anchor_matches(rule, start) {
        return true;
    }
    other_time_residue(rule, start, unit)
}

fn anchor_matches(rule: &Rule, start: CivilDateTime) -> bool {
    (!rule.has(HOUR) || rule.hour & (1 << start.hour()) != 0)
        && (rule.frequency > Frequency::Minutely
            || !rule.has(MINUTE)
            || rule.minute & (1 << start.minute()) != 0)
        && (rule.frequency > Frequency::Secondly
            || !rule.has(SECOND)
            || rule.second & (1 << start.second()) != 0)
}

// #[gamma::skip(fn_value.bool_true, tag = "timeout", reason = "The impossible interval search timed out without residue pruning.")]
fn other_time_residue(rule: &Rule, start: CivilDateTime, unit: i64) -> bool {
    // #[gamma::skip(arith.mul_to_add, literal.int_decrement, literal.int_to_one, tag = "timeout", reason = "The impossible interval search timed out without residue pruning.")]
    let residue_modulus = gcd(i64::from(rule.interval) * unit, 86_400);
    // The anchor failed its filters and every step returns to the same clock.
    // #[gamma::skip(cond.always_false, literal.int_decrement, literal.int_increment, literal.int_to_zero, tag = "equivalent", reason = "With a whole-day modulus only the already rejected anchor clock can match.")]
    if residue_modulus == 86_400 {
        return false;
    }
    let anchor = start.unix_seconds().div_euclid(unit) * unit;
    let Grid {
        hours,
        minutes,
        seconds,
    } = residue_grid(rule);
    bits(hours).any(|hour| {
        bits(minutes).any(|minute| {
            let base = i64::from(hour) * 3600 + i64::from(minute) * 60 - anchor;
            bits(seconds).any(|second| (base + i64::from(second)) % residue_modulus == 0)
        })
    })
}

fn residue_grid(rule: &Rule) -> Grid {
    let hours = if rule.has(HOUR) {
        rule.hour
    } else {
        (1 << 24) - 1
    };
    let minutes = if rule.frequency > Frequency::Minutely {
        1
    } else if rule.has(MINUTE) {
        rule.minute
    } else {
        (1_u64 << 60) - 1
    };
    let seconds = if rule.frequency > Frequency::Secondly {
        1
    } else if rule.has(SECOND) {
        rule.second
    } else {
        (1_u64 << 60) - 1
    };
    Grid {
        hours,
        minutes,
        seconds,
    }
}

fn period_days(rule: &Rule, period: CivilDateTime) -> (i64, i64) {
    let first = period.date().unix_days();
    match rule.frequency {
        Frequency::Yearly => (
            first,
            first
                + if is_leap_year(period.year()) {
                    366
                } else {
                    365
                },
        ),
        Frequency::Monthly => (
            first,
            // #[gamma::skip(arith.add_to_mul, tag = "timeout", reason = "Recorded timeout: multiplying an absolute day by the month length expands a monthly period into years of date scans.")]
            first + i64::from(days_in_month(period.year(), period.month())),
        ),
        Frequency::Weekly => {
            let back = (i64::from(period.date().weekday() as u8) - rule.wkst).rem_euclid(7);
            (first - back, first - back + 7)
        }
        _ => (first, first + 1),
    }
}

fn date_matches(rule: &Rule, start: CivilDate, period: CivilDateTime, date: CivilDate) -> bool {
    #[cfg(test)]
    model_tests::record_date_query();
    if rule.has(MONTH) && rule.month & (1 << date.month()) == 0 {
        return false;
    }
    if rule.has(MONTHDAY)
        && !rule.monthday.matches(
            i32::from(date.day()),
            i32::from(days_in_month(date.year(), date.month())),
        )
    {
        return false;
    }
    if rule.has(YEARDAY)
        && (date.year() != period.year()
            || !rule.yearday.matches(
                i32::from(date.ordinal()),
                if is_leap_year(date.year()) { 366 } else { 365 },
            ))
    {
        return false;
    }
    if rule.has(WEEKNO) {
        let day = date.unix_days();
        let week_year = date.year();
        let first = week_start(week_year, rule.wkst);
        let (first, end) = if day < first {
            (week_start(week_year - 1, rule.wkst), first)
        } else {
            let end = week_start(week_year + 1, rule.wkst);
            if day >= end {
                (end, week_start(week_year + 2, rule.wkst))
            } else {
                (first, end)
            }
        };
        if !rule.weekno.matches(
            i32::try_from((date.unix_days() - first) / 7 + 1).unwrap_or_default(),
            i32::try_from((end - first) / 7).unwrap_or_default(),
        ) {
            return false;
        }
    }
    if rule.has(DAY) {
        let weekday = date.weekday() as usize;
        let ordinary = rule.weekdays & (1 << weekday) != 0;
        if !ordinary {
            if !rule.ordinal {
                return false;
            }
            #[cfg(test)]
            model_tests::record_ordinal_read();
            let monthly = rule.frequency == Frequency::Monthly || rule.has(MONTH);
            let ordinal = if monthly {
                i32::from(date.day())
            } else {
                i32::from(date.ordinal())
            };
            let size = if monthly {
                i32::from(days_in_month(date.year(), date.month()))
            } else if is_leap_year(date.year()) {
                366
            } else {
                365
            };
            let forward = (ordinal - 1) / 7 + 1;
            let backward = -((size - ordinal) / 7 + 1);
            if !(rule.day[weekday].has(forward) || rule.day[weekday].has(backward)) {
                return false;
            }
        }
    }
    let expands_day = rule.has(DAY | MONTHDAY | YEARDAY | WEEKNO);
    match rule.frequency {
        Frequency::Weekly if !rule.has(DAY) => date.weekday() == start.weekday(),
        Frequency::Monthly if !expands_day => date.day() == start.day(),
        Frequency::Yearly if !expands_day => {
            date.day() == start.day() && (rule.has(MONTH) || date.month() == start.month())
        }
        _ => true,
    }
}

// Jan 4 is always in week one: the first week has at least four days.
fn week_start(year: i32, wkst: i64) -> i64 {
    // Adjacent week years 0 and 10000 can label dates at the calendar bounds.
    // 0001-01-01 is Unix day -719162, the same anchor as CivilDate conversion.
    let previous = i64::from(year) - 1;
    let jan4 = previous * 365 + previous.div_euclid(4) - previous.div_euclid(100)
        + previous.div_euclid(400)
        - 719_162
        + 3;
    jan4 - ((jan4 + 3).rem_euclid(7) - wkst).rem_euclid(7)
}

const fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    a
}

fn rank_number(value: u32) -> i32 {
    // A full Gregorian year has at most 366 * 86400 candidates.
    i32::try_from(value).unwrap_or(
        // #[gamma::skip(expr.decrement, tag = "equivalent", reason = "Every internal rank is at most 366 times 86400 and fits i32, so this fallback is never read.")]
        i32::MAX,
    )
}

#[cfg(test)]
mod tests {
    use super::Rule;
    use super::{Engine, Grid, Start, TimeDomain, date_matches, next_time_floor};
    use crate::core::{CivilDateTime, TimeZoneResolver, Utc};
    use ::core::cell::Cell;
    use std::{format, vec::Vec};

    #[test]
    fn positive_and_negative_week_numbers_use_the_actual_week_year() {
        for (year, month, day, week, backwards) in [
            (2014, 12, 29, 1, 53),
            (2015, 1, 1, 1, 53),
            (2015, 12, 31, 53, 1),
            (2016, 1, 1, 53, 1),
            (2016, 1, 3, 53, 1),
            (2016, 1, 4, 1, 52),
            (2016, 12, 31, 52, 1),
            (2017, 1, 1, 52, 1),
            (2017, 1, 2, 1, 52),
        ] {
            let date = CivilDateTime::new(year, month, day, 0, 0, 0)
                .expect("date")
                .date();
            let period = CivilDateTime::new(year, 1, 1, 0, 0, 0).expect("period");
            for (number, expected) in [
                (week, true),
                (-backwards, true),
                (if week == 1 { 2 } else { 1 }, false),
                (if backwards == 1 { -2 } else { -1 }, false),
            ] {
                let source = format!("FREQ=YEARLY;BYWEEKNO={number};WKST=MO");
                let rule = Rule::parse(&source).expect("rule");
                assert_eq!(
                    date_matches(&rule, period.date(), period, date),
                    expected,
                    "{source}, {date:?}",
                );
            }
        }
    }

    #[test]
    fn variable_offset_probe_work_includes_discarded_copies() {
        use crate::core::{LocalResolution, ResolveError, Timestamp};
        struct Zone(Cell<u32>);
        impl TimeZoneResolver for Zone {
            fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
                Utc.local_at(instant)
            }
            fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
                self.0.set(self.0.get() + 1);
                Utc.resolve(local)
            }
            fn offset_bounds(&self) -> (i32, i32) {
                (0, 1)
            }
        }
        let zone = Zone(Cell::new(0));
        let work = super::Work::default();
        let start = Start::new(
            CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date"),
            TimeDomain::Zoned,
        );
        let rule = Rule::parse("FREQ=DAILY;BYSECOND=0,1,2;BYSETPOS=1;COUNT=3").expect("rule");
        assert_eq!(
            zone.local_at(Timestamp(start.local.unix_seconds())),
            Ok(start.local)
        );
        let mut cursor = rule
            .cursor(start, &zone as &dyn TimeZoneResolver)
            .expect("cursor");
        cursor.engine.work = Some(&work);
        for day in 1..=3 {
            assert_eq!(
                cursor.next().expect("next").expect("occurrence").local,
                CivilDateTime::new(2024, 1, day, 0, 0, 0).expect("date")
            );
        }
        assert_eq!(cursor.next(), None);
        assert!(work.preparations.get() > cursor.engine.prepared_periods);
        assert!(work.candidates.get() > cursor.engine.candidate_reads.get());
        assert!(work.preparations.get() <= 10);
        assert!(work.candidates.get() <= 56);
        assert!(zone.0.get() <= 59);
        assert!(work.periods.borrow().len() <= 4);
    }

    #[test]
    fn positional_probe_accounting_matches_fixed_offset_streams() {
        use crate::core::{LocalResolution, ResolveError, Timestamp};

        struct Zone {
            calls: Cell<u32>,
            width: i32,
            fail_local: Cell<Option<CivilDateTime>>,
        }
        impl TimeZoneResolver for Zone {
            fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
                Utc.local_at(instant)
            }
            fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
                self.calls.set(self.calls.get() + 1);
                if self.fail_local.get() == Some(local) {
                    return Err(ResolveError::OutOfRange);
                }
                Utc.resolve(local)
            }
            fn offset_bounds(&self) -> (i32, i32) {
                (0, self.width)
            }
        }
        let start = Start::new(
            CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date"),
            TimeDomain::Zoned,
        );
        for frequency in ["DAILY", "MONTHLY", "YEARLY"] {
            for times in [
                "BYHOUR=0;BYMINUTE=0;BYSECOND=0",
                "BYHOUR=0,1;BYMINUTE=0,30;BYSECOND=0,30",
            ] {
                for position in [1, -1] {
                    for count in [2, 32] {
                        let text = format!(
                            "FREQ={frequency};{times};BYDAY=MO,TU,WE,TH,FR,SA,SU;\
                             BYSETPOS={position};COUNT={count}"
                        );
                        let rule = Rule::parse(&text).expect("rule");
                        let expected: Vec<_> = rule
                            .cursor(start, &Utc as &dyn TimeZoneResolver)
                            .expect("cursor")
                            .collect();
                        for width in [0, 1, 1800, 86_400] {
                            let zone = Zone {
                                calls: Cell::new(0),
                                width,
                                fail_local: Cell::new(None),
                            };
                            let work = super::Work::default();
                            assert_eq!(
                                zone.local_at(Timestamp(start.local.unix_seconds())),
                                Ok(start.local)
                            );
                            let mut cursor = rule
                                .cursor(start, &zone as &dyn TimeZoneResolver)
                                .expect("cursor");
                            cursor.engine.work = Some(&work);
                            let actual: Vec<_> = cursor.by_ref().collect();
                            assert_eq!(actual, expected, "{text}, width={width}");
                            assert_eq!(cursor.next(), None);
                            assert_eq!(cursor.next(), None);
                            let periods = work.periods.borrow().len();
                            assert!(
                                work.preparations.get()
                                    >= u32::try_from(periods).expect("period count")
                            );
                            assert_positional_work(
                                &work,
                                zone.calls.get(),
                                frequency,
                                times,
                                position,
                                count,
                                width,
                            );
                            if frequency == "DAILY"
                                && width == 1
                                && position == 1
                                && times.contains(',')
                            {
                                let mut retry = rule
                                    .cursor(start, &zone as &dyn TimeZoneResolver)
                                    .expect("cursor");
                                assert_eq!(retry.next(), Some(expected[0]));
                                zone.fail_local.set(Some(
                                    CivilDateTime::new(2024, 1, 1, 0, 0, 30).expect("date"),
                                ));
                                assert_eq!(
                                    retry.next(),
                                    Some(Err(super::Error::TimeZone(ResolveError::OutOfRange)))
                                );
                                assert_eq!(retry.next(), None);
                                assert_eq!(retry.next(), None);
                            }
                        }
                    }
                }
            }
        }
    }

    fn assert_positional_work(
        work: &super::Work,
        calls: u32,
        frequency: &str,
        times: &str,
        position: i32,
        count: u32,
        width: i32,
    ) {
        let preparation_limit = if width == 0 { count } else { 5 * count - 2 };
        assert!(
            work.preparations.get() <= preparation_limit,
            "{frequency}, width={width}"
        );
        let days = match frequency {
            "DAILY" => 1,
            "MONTHLY" => 31,
            _ => 366,
        };
        let times_per_day = if times.contains(',') { 8 } else { 1 };
        let candidate_limit = if width == 0 {
            count
        } else {
            2 * preparation_limit * days * times_per_day
        };
        assert!(
            work.candidates.get() <= candidate_limit,
            "{frequency}, width={width}"
        );
        assert!(
            calls <= candidate_limit + 2 * count,
            "{frequency}, width={width}"
        );
        if frequency == "DAILY" && width == 1 && position == 1 && count == 32 && times.contains(',')
        {
            assert!(work.preparations.get() <= 126);
            assert!(work.candidates.get() <= 2002);
            assert!(calls <= 2034);
        }
    }

    #[test]
    fn impossible_subdaily_rules_scan_days_not_clock_ticks() {
        let start = Start::new(
            CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date"),
            TimeDomain::Utc,
        );
        for source in [
            "FREQ=SECONDLY;BYMONTH=2;BYMONTHDAY=30",
            "FREQ=MINUTELY;BYMONTH=2;BYMONTHDAY=30",
        ] {
            let rule = Rule::parse(source).expect("rule");
            let mut cursor = rule
                .cursor(start, &Utc as &dyn TimeZoneResolver)
                .expect("cursor");
            assert_eq!(cursor.next(), None);
            // One Gregorian cycle plus the initial lower-bound period.
            assert!(cursor.engine.prepared_periods <= 146_098);
            assert_eq!(cursor.engine.candidate_reads.get(), 0);
            assert_eq!(cursor.next(), None);
            assert_eq!(cursor.next(), None);
        }
        let rule = Rule::parse("FREQ=SECONDLY;INTERVAL=60;BYSECOND=1").expect("rule");
        let mut cursor = rule
            .cursor(start, &Utc as &dyn TimeZoneResolver)
            .expect("cursor");
        assert_eq!(cursor.next(), None);
        assert_eq!(cursor.engine.prepared_periods, 0);
        assert_eq!(cursor.next(), None);
    }

    #[test]
    fn dense_yearly_setpos_selects_ranks_without_a_second_scan() {
        let start = Start::new(
            CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date"),
            TimeDomain::Utc,
        );
        let mut rule = Rule::parse(
            "FREQ=YEARLY;COUNT=2;BYDAY=MO,TU,WE,TH,FR,SA,SU;\
             BYHOUR=0;BYMINUTE=0;BYSECOND=0;BYSETPOS=-1",
        )
        .expect("rule");
        rule.hour = (1 << 24) - 1;
        rule.minute = (1 << 60) - 1;
        rule.second = (1 << 60) - 1;
        let mut cursor = rule
            .cursor(start, &Utc as &dyn TimeZoneResolver)
            .expect("cursor");
        assert_eq!(
            cursor.next().expect("first").expect("occurrence").local,
            CivilDateTime::new(2024, 12, 31, 23, 59, 59).expect("date"),
        );
        assert_eq!(
            cursor.next().expect("second").expect("occurrence").local,
            CivilDateTime::new(2025, 12, 31, 23, 59, 59).expect("date"),
        );
        assert_eq!(cursor.engine.prepared_periods, 2);
        assert_eq!(cursor.engine.candidate_reads.get(), 2);
        assert_eq!(cursor.next(), None);
    }

    #[cfg(feature = "chrono")]
    #[test]
    fn positional_gap_candidates_do_not_consume_valid_ranks() {
        let zone = crate::chrono::ChronoResolver::new("America/New_York").expect("timezone");
        let local = CivilDateTime::new(2024, 3, 10, 0, 0, 0).expect("date");
        let rule =
            Rule::parse("FREQ=DAILY;BYHOUR=2,3;BYMINUTE=30;BYSETPOS=1").expect("positional rule");
        let mut engine = Engine::new(
            &rule,
            Start::new(local, TimeDomain::Zoned),
            &zone as &dyn TimeZoneResolver,
            zone.offset_bounds(),
        );
        assert_eq!(
            engine.next_local().expect("skip nonexistent candidate"),
            Some(CivilDateTime::new(2024, 3, 10, 3, 30, 0).expect("date"))
        );
        assert_eq!(engine.valid_rank, 1);
    }

    #[test]
    fn local_engines_stop_before_out_of_window_periods_and_candidates() {
        use crate::core::Timestamp;
        use ::core::ops::Bound;
        let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date");
        let rule = Rule::parse("FREQ=DAILY;BYHOUR=9").expect("rule");
        for upper in [
            Timestamp(local.unix_seconds() - 1),
            Timestamp(local.unix_seconds() + 3600),
        ] {
            let mut engine = Engine::new(
                &rule,
                Start::new(local, TimeDomain::Utc),
                &Utc as &dyn TimeZoneResolver,
                (0, 0),
            );
            engine.upper = Bound::Included(upper);
            assert_eq!(engine.next_local().expect("bounded engine"), None);
            assert_eq!(engine.period, None);
            assert_eq!(engine.next_local().expect("fused engine"), None);
        }
    }

    #[test]
    fn candidate_grid_and_calendar_boundaries_are_checked() {
        let local = CivilDateTime::new(9999, 12, 31, 23, 59, 59).expect("date");
        let start = Start::new(local, TimeDomain::Utc);
        // Multi-day periods use first_day to reconstruct the selected date.
        let rule = Rule::parse("FREQ=WEEKLY;WKST=FR").expect("rule");
        let mut engine = Engine::new(&rule, start, &Utc as &dyn TimeZoneResolver, (0, 0));
        assert_eq!(engine.candidate(0), None);
        for grid in [
            Grid {
                hours: 1,
                minutes: 0,
                seconds: 1,
            },
            Grid {
                hours: 1,
                minutes: 1,
                seconds: 0,
            },
        ] {
            assert_eq!(grid.at(local.date(), 0), None);
            assert_eq!(grid.at(local.date(), 1), None);
        }
        engine.prepare(local).expect("period");
        assert_eq!(engine.candidate(0), Some(local));
        assert_eq!(engine.candidate(1), None);
        engine.first_day += 1;
        assert_eq!(
            engine.next_local().expect("out-of-calendar candidate"),
            None
        );
        assert_eq!(engine.next_local().expect("fused local engine"), None);
        let clock_rule = Rule::parse("FREQ=MINUTELY;BYMINUTE=0").expect("rule");
        assert_eq!(next_time_floor(&clock_rule, local), None);
        let leap = CivilDateTime::new(2024, 12, 30, 0, 0, 0).expect("date");
        let ordinal = Rule::parse("FREQ=YEARLY;BYDAY=-1MO").expect("rule");
        assert!(date_matches(&ordinal, leap.date(), leap, leap.date()));
        let weekday = Rule::parse("FREQ=DAILY;BYDAY=TU").expect("rule");
        assert!(!date_matches(&weekday, leap.date(), leap, leap.date()));
    }
}

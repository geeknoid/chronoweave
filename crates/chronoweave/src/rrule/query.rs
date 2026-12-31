use super::cursor::{next_stride, utc_occurrence};
use super::{
    Cursor, Error, Occurrence, RecurrenceSet, Rule, SetCursor, Start, TimeDomain, WorkBudget,
};
use crate::core::{TimeZoneResolver, Timestamp, Window};
use ::core::ops::{Bound, RangeBounds};

fn after(lower: Bound<Timestamp>) -> Option<Timestamp> {
    match lower {
        Bound::Included(t) => Some(Timestamp(t.0.saturating_sub(1))),
        // #[gamma::skip(option.some_to_none, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
        Bound::Excluded(t) => Some(t),
        Bound::Unbounded => None,
    }
}

pub(super) trait QueryCursor: Iterator<Item = Result<Occurrence, Error>> {
    fn seek_query(&mut self, after: Timestamp);
    fn upper_query(&mut self, upper: Bound<Timestamp>);
}

pub(super) fn window<I: QueryCursor>(
    mut cursor: I,
    range: impl RangeBounds<Timestamp>,
    limit: usize,
) -> Window<I> {
    let lower = range.start_bound().cloned();
    let upper = range.end_bound().cloned();
    cursor.upper_query(upper);
    if let Some(after) = after(lower) {
        cursor.seek_query(after);
    }
    Window::new(cursor, lower, upper, limit, |value| {
        value.as_ref().ok().map(|value| value.instant)
    })
}

impl<Z: TimeZoneResolver + ?Sized> QueryCursor for Cursor<'_, Z> {
    fn seek_query(&mut self, after: Timestamp) {
        self.seek(after);
    }
    fn upper_query(&mut self, upper: Bound<Timestamp>) {
        self.set_upper_bound(upper);
    }
}

impl<Z: TimeZoneResolver + ?Sized, const R: usize, const D: usize> QueryCursor
    for SetCursor<'_, Z, R, D>
{
    fn seek_query(&mut self, after: Timestamp) {
        self.seek(after);
    }
    fn upper_query(&mut self, upper: Bound<Timestamp>) {
        self.set_upper_bound(upper);
    }
}
impl Rule {
    /// Return rule occurrences in a UTC date range, up to `limit` results.
    ///
    /// Use [`Bound::Included`] or [`Bound::Excluded`] to select each boundary's inclusion.
    /// Reversed windows and zero limits return no occurrences after initial domain and bounds validation.
    /// Equal endpoints return no occurrences unless both endpoints are included.
    ///
    /// Rules without COUNT can skip history while retaining DTSTART defaults and whole-period BYSETPOS.
    /// They do not resolve skipped historical candidates.
    /// COUNT rules examine history to retain valid occurrence counts and historical timezone errors.
    ///
    /// This example fills a calendar window without changing the rule's DTSTART:
    ///
    /// ```
    /// use std::ops::Bound;
    /// use chronoweave::{
    ///     core::{CivilDateTime, Timestamp, Utc},
    ///     rrule::{Rule, Start, TimeDomain},
    /// };
    ///
    /// let start = Start::new(CivilDateTime::new(2024, 1, 1, 9, 0, 0)?, TimeDomain::Utc);
    /// let lower = Timestamp(CivilDateTime::new(2024, 1, 2, 9, 0, 0)?.unix_seconds());
    /// let upper = Timestamp(CivilDateTime::new(2024, 1, 4, 9, 0, 0)?.unix_seconds());
    /// let rule = Rule::parse("FREQ=DAILY;COUNT=5")?;
    /// let days: Result<Vec<_>, _> = rule
    ///     .between(start, (Bound::Included(lower), Bound::Excluded(upper)), 10, &Utc)?
    ///     .map(|value| value.map(|occurrence| occurrence.local.day()))
    ///     .collect();
    /// assert_eq!(days?, [2, 3]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// Returns cursor construction errors. Iteration returns an error once, then stops.
    pub fn between<'a, Z: TimeZoneResolver + ?Sized>(
        &self,
        start: Start,
        range: impl RangeBounds<Timestamp>,
        limit: usize,
        zone: &'a Z,
    ) -> Result<Window<Cursor<'a, Z>>, Error> {
        Ok(window(self.cursor(start, zone)?, range, limit))
    }

    /// Query a range with a shared limit on replay and candidate expansion.
    ///
    /// # Errors
    /// Returns the same construction errors as [`Self::between`].
    /// Iteration returns [`Error::WorkLimit`] once on budget exhaustion.
    pub fn between_with_work_budget<'a, Z: TimeZoneResolver + ?Sized>(
        &self,
        start: Start,
        range: impl RangeBounds<Timestamp>,
        limit: usize,
        zone: &'a Z,
        budget: &'a WorkBudget,
    ) -> Result<Window<Cursor<'a, Z>>, Error> {
        Ok(window(
            self.cursor_with_work_budget(start, zone, budget)?,
            range,
            limit,
        ))
    }
    /// First rule occurrence strictly after an arbitrary instant.
    ///
    /// # Errors
    /// Retains the historical timezone-error behavior documented by [`Self::between`].
    pub fn next_after<Z: TimeZoneResolver + ?Sized>(
        &self,
        start: Start,
        after: Timestamp,
        zone: &Z,
    ) -> Result<Option<Occurrence>, Error> {
        if start.domain == TimeDomain::Utc
            && let Some(stride) = self.utc_stride()
        {
            return Ok(
                next_stride(self, start.local.unix_seconds(), stride, after).map(utc_occurrence)
            );
        }
        self.between(
            start,
            (Bound::Excluded(after), Bound::Unbounded),
            // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "next_after polls only once, so limits one and two permit the same single result.")]
            1,
            zone,
        )?
        .next()
        .transpose()
    }
}
impl<const R: usize, const D: usize> RecurrenceSet<R, D> {
    /// Return set occurrences in a UTC date range, up to `limit` results.
    ///
    /// Endpoints follow [`Bound`] inclusion rules, as in [`Rule::between`].
    /// Results include RDATE additions, remove EXDATE exclusions, and contain no duplicate instants.
    /// Each rule retains its own COUNT and UNTIL boundaries.
    /// Rules with COUNT retain the historical timezone-error behavior documented by [`Rule::between`].
    ///
    /// # Errors
    /// Returns domain or offset-bounds errors.
    /// Iteration returns resolver errors once, then stops.
    pub fn between<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        range: impl RangeBounds<Timestamp>,
        limit: usize,
        zone: &'a Z,
    ) -> Result<Window<SetCursor<'a, Z, R, D>>, Error> {
        Ok(window(self.cursor(zone)?, range, limit))
    }
    /// Query a range with one work allowance shared by all set streams.
    ///
    /// # Errors
    /// Returns the same errors as [`Self::between`], plus [`Error::WorkLimit`] during iteration.
    pub fn between_with_work_budget<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        range: impl RangeBounds<Timestamp>,
        limit: usize,
        zone: &'a Z,
        budget: &'a WorkBudget,
    ) -> Result<Window<SetCursor<'a, Z, R, D>>, Error> {
        Ok(window(
            self.cursor(zone)?.with_work_budget(budget),
            range,
            limit,
        ))
    }
    /// First set occurrence strictly after a query instant.
    ///
    /// # Errors
    /// Returns the same construction and iteration errors as [`Self::between`].
    pub fn next_after<Z: TimeZoneResolver + ?Sized>(
        &self,
        after: Timestamp,
        zone: &Z,
    ) -> Result<Option<Occurrence>, Error> {
        self.between(
            (Bound::Excluded(after), Bound::Unbounded),
            // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "next_after polls only once, so limits one and two permit the same single result.")]
            1,
            zone,
        )?
        .next()
        .transpose()
    }
}

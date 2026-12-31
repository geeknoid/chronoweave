use super::cursor::{bounds, next_stride, utc_occurrence, validate_start};
use super::date_tree::DateTree;
use super::date_tree_iter::DateTreeIter;
use super::recurrence_set::{
    SetStorage, merge_dates, merge_next, merge_utc, parse_into, validate_label, write_property,
};
use super::{Cursor, Error, Occurrence, Rule, Start, TimeDomain};
use crate::core::{CivilDateTime, TimeZoneResolver, Timestamp, Window};
use ::core::iter;
use ::core::{
    cmp::Reverse,
    fmt,
    iter::FusedIterator,
    mem,
    ops::{Bound, RangeBounds},
};
use alloc::{
    collections::{BinaryHeap, binary_heap::PeekMut},
    vec::Vec,
};

#[cfg(test)]
#[test]
fn utc_shortcuts_preserve_earlier_origins_and_local_metadata() {
    use crate::core::{FixedOffset, Utc};
    let limits = SetLimits { rules: 2, dates: 1 };
    let zone = FixedOffset::new(3600).expect("offset");
    let mut set = AllocRecurrenceSet::parse(
        "DTSTART:19700101T000000Z\nRDATE:19700102T000000Z",
        None,
        limits,
    )
    .expect("set");
    let mut cursor = set.cursor(&zone).expect("cursor");
    assert!(cursor.ordered);
    assert_eq!(
        cursor.next().expect("start").expect("UTC").instant,
        Timestamp(0)
    );
    assert!(cursor.next_date.is_none());
    assert!(cursor.next().is_some());
    assert_eq!(cursor.next(), None);
    assert!(cursor.done);
    set.add_rule(Rule::parse("FREQ=MONTHLY;COUNT=2").expect("rule"))
        .expect("capacity");
    set.add_rule(Rule::parse("FREQ=DAILY;COUNT=2").expect("rule"))
        .expect("capacity");
    assert_eq!(
        set.first_repeat, None,
        "non-stride sets cannot use a cached repeat"
    );
    assert_eq!(
        set.next_after(Timestamp(-1), &zone)
            .expect("query")
            .expect("origin")
            .instant,
        Timestamp(0)
    );

    let local = AllocRecurrenceSet::parse(
        "DTSTART:19700101T010000\nRRULE:FREQ=DAILY;COUNT=2",
        None,
        limits,
    )
    .expect("set");
    assert!(local.cursor(&Utc).expect("cursor").ordered);
    let second = local
        .cursor(&zone)
        .expect("cursor")
        .nth(1)
        .expect("day")
        .expect("resolved");
    assert_eq!(second.instant, Timestamp(86400));
    assert_eq!(second.local.hour(), 1);
}

#[cfg(test)]
#[test]
fn stride_heads_start_at_the_origin_and_seek_without_replaying_history() {
    use super::query::QueryCursor as _;
    use crate::core::Utc;

    let set = AllocRecurrenceSet::parse(
        "DTSTART:19700101T000000Z\nRRULE:FREQ=SECONDLY;INTERVAL=3",
        None,
        SetLimits { rules: 1, dates: 0 },
    )
    .expect("set");
    for (after, expected) in [(None, 0), (Some(Timestamp(1_000_000)), 1_000_002)] {
        let mut cursor = set.make_cursor(&Utc, true).expect("window cursor");
        if let Some(after) = after {
            cursor.seek_query(after);
        }
        // DTSTART is an independent inclusion, so inspect the queued rule head.
        assert_eq!(
            cursor.next().expect("start").expect("UTC").instant,
            Timestamp(0)
        );
        let Reverse((instant, _, _)) = cursor.pending.peek().expect("rule head");
        assert_eq!(*instant, Timestamp(expected));
    }
}

#[cfg(test)]
#[test]
fn adding_a_rule_uses_an_available_slot_without_reserving_a_second_one() {
    use crate::core::CivilDateTime;
    let start = Start::new(
        CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start"),
        TimeDomain::Utc,
    );
    let mut set = AllocRecurrenceSet::new(start, SetLimits { rules: 4, dates: 0 }).expect("set");
    set.rules = Vec::with_capacity(4);
    let rule = Rule::parse("FREQ=DAILY;COUNT=2").expect("rule");
    for _ in 0..4 {
        set.add_rule(rule).expect("rule");
    }
    assert_eq!(
        set.rules.capacity(),
        4,
        "available capacity must not trigger another allocation"
    );
}

/// Explicit construction limits for runtime-sized recurrence input.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct SetLimits {
    /// Maximum number of independent rules.
    pub rules: usize,
    /// Maximum number of each of RDATE and EXDATE. DTSTART is separate.
    pub dates: usize,
}

/// A recurrence set whose storage grows up to caller-supplied limits.
///
/// Use this type when the number of rules and dates is known only at runtime.
/// Insertion and cursor construction can allocate.
/// Cursor storage grows with the number of rules.
/// Normal `next()` calls do not allocate.
///
/// The set has no timezone label, so it cannot implement Serde by itself.
/// Enable `serde` and use `AllocRecurrenceSpecification` to save its limits, label, and policies.
///
/// A balanced tree indexes sorted blocks of explicit dates.
/// Insertion takes O(log n) time and moves dates only within a block.
/// For UTC sets without a work budget, a window seeks to its first date in O(log n) time.
/// Otherwise it scans the lists for each candidate to preserve work counts and resolver errors.
/// The cursor merges rules in a priority queue. It advances only rules tied at the last instant.
/// If every UTC rule repeats at a fixed interval, `between` stores only the next result per rule.
///
/// ```
/// use chronoweave::{
///     core::{CivilDateTime, Utc},
///     rrule::{AllocRecurrenceSet, SetLimits, Start, TimeDomain},
/// };
/// let start = Start::new(CivilDateTime::new(2024, 1, 1, 9, 0, 0)?, TimeDomain::Utc);
/// let set = AllocRecurrenceSet::new(start, SetLimits { rules: 2, dates: 1000 })?;
/// let first = set.cursor(&Utc)?.next().transpose()?;
/// assert_eq!(first.map(|value| value.local), Some(start.local));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AllocRecurrenceSet {
    start: Start,
    limits: SetLimits,
    rules: Vec<Rule>,
    rdates: DateTree,
    exdates: DateTree,
    all_utc: bool,
    all_strides: bool,
    first_repeat: Option<Timestamp>,
}
impl AllocRecurrenceSet {
    /// Create a set that includes DTSTART and grows up to `limits`.
    ///
    /// Construction does not allocate storage for unused capacity.
    ///
    /// # Errors
    /// Rejects invalid DATE starts.
    pub fn new(start: Start, limits: SetLimits) -> Result<Self, Error> {
        validate_start(start)?;
        Ok(Self {
            start,
            limits,
            rules: Vec::new(),
            rdates: DateTree::default(),
            exdates: DateTree::default(),
            all_utc: start.domain == TimeDomain::Utc,
            all_strides: true,
            first_repeat: None,
        })
    }
    /// DTSTART and its domain.
    #[must_use]
    pub const fn start(&self) -> Start {
        self.start
    }
    /// Limits applied independently to rule and date collections.
    #[must_use]
    pub const fn limits(&self) -> SetLimits {
        self.limits
    }
    /// Add a rule, with domain validation deferred to cursor construction.
    ///
    /// # Errors
    /// Returns `Capacity` on limit or allocation failure.
    pub fn add_rule(&mut self, rule: Rule) -> Result<&mut Self, Error> {
        if self.rules.len() == self.limits.rules {
            return Err(Error::Capacity);
        }
        self.rules
            .try_reserve(1)
            .map_err(|_error| Error::Capacity)?;
        if self.all_strides {
            if let Some(stride) = rule.utc_stride() {
                let origin = self.start.local.unix_seconds();
                if let Some(next) = next_stride(&rule, origin, stride, Timestamp(origin))
                    // #[gamma::skip(relational.lt_to_le, tag = "equivalent", reason = "Replacing a timestamp with an equal timestamp does not change the minimum.")]
                    && self.first_repeat.is_none_or(|old| next < old)
                {
                    self.first_repeat = Some(next);
                }
            } else {
                self.all_strides = false;
            }
        }
        self.rules.push(rule);
        Ok(self)
    }
    /// Add a tagged inclusion, preserving insertion order for equal local values.
    ///
    /// # Errors
    /// Rejects DATE mixtures, invalid DATE starts, limits and allocation failure.
    pub fn add_rdate_value(&mut self, value: Start) -> Result<&mut Self, Error> {
        validate_value(self.start, value)?;
        self.rdates.insert(value, self.limits.dates)?;
        self.all_utc &= value.domain == TimeDomain::Utc;
        Ok(self)
    }
    /// Add a tagged exclusion.
    ///
    /// # Errors
    /// Returns the same validation and storage errors as `add_rdate_value`.
    pub fn add_exdate_value(&mut self, value: Start) -> Result<&mut Self, Error> {
        validate_value(self.start, value)?;
        self.exdates.insert(value, self.limits.dates)?;
        self.all_utc &= value.domain == TimeDomain::Utc;
        Ok(self)
    }
    /// Parse the same properties and folds accepted by fixed sets.
    ///
    /// # Errors
    /// Returns import errors or `Capacity` if a storage limit is exceeded or allocation fails.
    pub fn parse(
        input: impl AsRef<str>,
        tzid: Option<&str>,
        limits: SetLimits,
    ) -> Result<Self, Error> {
        parse_into(input.as_ref(), tzid, |start| Self::new(start, limits))
    }
    /// Parse folded UTF-8 bytes using the same limits as [`Self::parse`].
    ///
    /// # Errors
    /// Rejects invalid UTF-8, invalid properties, and buffer, storage, or allocation overflow.
    pub fn parse_bytes(
        input: impl AsRef<[u8]>,
        tzid: Option<&str>,
        limits: SetLimits,
    ) -> Result<Self, Error> {
        super::recurrence_set::parse_bytes_into(input.as_ref(), tzid, |start| {
            Self::new(start, limits)
        })
    }
    /// Iterate over unique UTC occurrences after applying additions and exclusions.
    ///
    /// Construction allocates storage for the rules.
    /// Iteration stops after exhaustion or its first error.
    ///
    /// # Errors
    /// Rejects rule domains, resolver bounds and allocation failure.
    pub fn cursor<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        zone: &'a Z,
    ) -> Result<AllocSetCursor<'a, Z>, Error> {
        self.make_cursor(zone, false)
    }

    fn make_cursor<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        zone: &'a Z,
        unbudgeted_window: bool,
    ) -> Result<AllocSetCursor<'a, Z>, Error> {
        bounds(self.start, zone)?;
        // Only a window prevents the caller from attaching a budget after construction.
        let strides = unbudgeted_window && self.all_utc && self.all_strides;
        let mut cursors = Vec::new();
        let mut pending = BinaryHeap::new();
        pending
            .try_reserve_exact(self.rules.len())
            .map_err(|_error| Error::Capacity)?;
        if !strides {
            cursors
                .try_reserve_exact(self.rules.len())
                .map_err(|_error| Error::Capacity)?;
            for rule in &self.rules {
                cursors.push(Cursor::new(&rule, self.start, zone)?);
            }
        }
        Ok(AllocSetCursor {
            set: self,
            zone,
            ordered: self.all_utc || zone.guarantees_utc(),
            // #[gamma::skip(expr.increment, tag = "equivalent", reason = "Both i64::MIN and its successor strictly precede every civil start.")]
            stride_after: strides.then_some(Timestamp(i64::MIN)),
            origin: Timestamp(self.start.local.unix_seconds()),
            next_date: Some(self.start.local),
            rdates: self.rdates.iter().peekable(),
            exdates: self.exdates.iter().peekable(),
            cursors,
            pending,
            last: None,
            done: false,
            budget: None,
        })
    }
    /// Canonical properties with an explicit external timezone label.
    ///
    /// # Errors
    /// Rejects missing/invalid labels required by zoned values.
    pub fn format<'a>(&'a self, tzid: Option<&'a str>) -> Result<AllocSetDescription<'a>, Error> {
        validate_label(
            tzid,
            self.start.domain == TimeDomain::Zoned
                || self
                    .rdates
                    .iter()
                    .chain(self.exdates.iter())
                    .any(|v| v.domain == TimeDomain::Zoned),
        )?;
        Ok(AllocSetDescription { set: self, tzid })
    }
    /// Export folded RFC 5545 content without allocating.
    ///
    /// # Errors
    /// Returns the same label validation errors as [`Self::format`].
    pub fn format_rfc<'a>(
        &'a self,
        tzid: Option<&'a str>,
    ) -> Result<super::ContentLines<AllocSetDescription<'a>>, Error> {
        self.format(tzid).map(super::ContentLines::new)
    }
    /// Return set occurrences in a UTC date range, up to `limit` results.
    ///
    /// Endpoint inclusion, empty windows, and COUNT history follow
    /// [`RecurrenceSet::between`](crate::rrule::RecurrenceSet::between).
    ///
    /// # Errors
    /// Returns cursor construction errors. Iteration returns an error once, then stops.
    pub fn between<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        range: impl RangeBounds<Timestamp>,
        limit: usize,
        zone: &'a Z,
    ) -> Result<Window<AllocSetCursor<'a, Z>>, Error> {
        Ok(super::query::window(
            self.make_cursor(zone, true)?,
            range,
            limit,
        ))
    }
    /// Query a range with one work budget shared across all streams.
    ///
    /// # Errors
    /// Returns construction errors, or [`Error::WorkLimit`] once during iteration.
    pub fn between_with_work_budget<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        range: impl RangeBounds<Timestamp>,
        limit: usize,
        zone: &'a Z,
        budget: &'a super::WorkBudget,
    ) -> Result<Window<AllocSetCursor<'a, Z>>, Error> {
        Ok(super::query::window(
            self.cursor(zone)?.with_work_budget(budget),
            range,
            limit,
        ))
    }
    /// First occurrence strictly after an instant.
    ///
    /// An all-UTC set checks each rule at most once without allocating a merge queue.
    /// If an exclusion removes the first candidate, the query falls back to a window.
    ///
    /// # Errors
    /// Returns the same errors as `between`.
    pub fn next_after<Z: TimeZoneResolver + ?Sized>(
        &self,
        after: Timestamp,
        zone: &Z,
    ) -> Result<Option<Occurrence>, Error> {
        if self.all_utc {
            // A single result needs one live rule cursor, not a queue of every rule.
            let origin = self.start.local.unix_seconds();
            if self.rules.is_empty() {
                return Ok(merge_dates(
                    &mut (origin > after.0).then_some(self.start.local),
                    |_| None,
                    // #[gamma::skip(literal.bool_flip, tag = "equivalent", reason = "UTC-only inclusion dates have already been deduplicated.")]
                    false,
                    &mut self.rdates.after(after).peekable(),
                    &mut self.exdates.after(after).peekable(),
                ));
            }
            let mut best = (origin > after.0).then_some(Timestamp(origin));
            if let Some(date) = self.rdates.after(after).next() {
                let instant = Timestamp(date.local.unix_seconds());
                // #[gamma::skip(relational.lt_to_le, tag = "equivalent", reason = "Replacing a timestamp with an equal timestamp does not change the minimum.")]
                if best.is_none_or(|old| instant < old) {
                    best = Some(instant);
                }
            }
            // All stride rules start at DTSTART. Until the first repeat,
            // their minimum is known without visiting each rule again.
            // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "The per-rule scan recomputes the same earliest UTC repeat as the cache.")]
            if self.all_strides && self.first_repeat.is_none_or(|next| after < next) {
                best = best.into_iter().chain(self.first_repeat).min();
            } else {
                for rule in &self.rules {
                    let candidate = if let Some(stride) = rule.utc_stride() {
                        next_stride(rule, origin, stride, after)
                    } else {
                        rule.next_after(self.start, after, zone)?
                            .map(|value| value.instant)
                    };
                    if let Some(instant) = candidate
                        // #[gamma::skip(relational.lt_to_le, tag = "equivalent", reason = "Replacing the minimum with an identical UTC timestamp leaves it unchanged.")]
                        && best.is_none_or(|old| instant < old)
                    {
                        best = Some(instant);
                    }
                }
            }
            let best = best.map(utc_occurrence);
            if best.is_none_or(|value| !self.exdates.contains_local(value.local)) {
                return Ok(best);
            }
            // For a run of exclusions, resume the regular merge rather than reseeking each rule.
        }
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

fn validate_value(start: Start, value: Start) -> Result<(), Error> {
    validate_start(value)?;
    if (start.domain == TimeDomain::Date) != (value.domain == TimeDomain::Date) {
        return Err(Error::DomainMismatch);
    }
    Ok(())
}
impl SetStorage for AllocRecurrenceSet {
    fn rule(&mut self, rule: &Rule) -> Result<(), Error> {
        self.add_rule(*rule).map(|_| ())
    }
    fn inclusion(&mut self, date: Start) -> Result<(), Error> {
        self.add_rdate_value(date).map(|_| ())
    }
    fn exclusion(&mut self, date: Start) -> Result<(), Error> {
        self.add_exdate_value(date).map(|_| ())
    }
}
/// Iterate over unique UTC occurrences from a runtime-sized recurrence set.
///
/// Storage is allocated during construction, not during normal `next()` calls.
/// The cursor stops after exhaustion or its first error.
pub struct AllocSetCursor<'a, Z: TimeZoneResolver + ?Sized> {
    set: &'a AllocRecurrenceSet,
    zone: &'a Z,
    ordered: bool,
    rdates: iter::Peekable<DateTreeIter<'a>>,
    exdates: iter::Peekable<DateTreeIter<'a>>,
    cursors: Vec<Cursor<'a, Z, &'a Rule>>,
    stride_after: Option<Timestamp>,
    origin: Timestamp,
    next_date: Option<CivilDateTime>,
    pending: BinaryHeap<Reverse<(Timestamp, usize, CivilDateTime)>>,
    last: Option<Timestamp>,
    done: bool,
    budget: Option<&'a super::WorkBudget>,
}
impl<Z: TimeZoneResolver + ?Sized> fmt::Debug for AllocSetCursor<'_, Z> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AllocSetCursor")
            .field("last", &self.last)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}
impl<Z: TimeZoneResolver + ?Sized> Iterator for AllocSetCursor<'_, Z> {
    type Item = Result<Occurrence, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        if self.ordered && self.budget.is_none() && self.set.rules.is_empty() {
            let value = merge_dates(
                &mut self.next_date,
                |_| None,
                !self.set.all_utc,
                &mut self.rdates,
                &mut self.exdates,
            );
            if let Some(value) = value {
                self.last = Some(value.instant);
            } else {
                self.done = true;
            }
            return value.map(Ok);
        }
        let next_rule = |last| {
            let head = next_pending(self.set.rules.len(), &mut self.pending, last, |index| {
                if let Some(after) = self.stride_after {
                    let rule = &self.set.rules[index];
                    let stride = rule.utc_stride().expect("fixed UTC interval");
                    // Only the winning heap entry needs conversion to a civil reading.
                    Ok(
                        next_stride(rule, self.origin.0, stride, last.unwrap_or(after)).map(
                            |instant| Occurrence {
                                instant,
                                local: self.set.start.local,
                            },
                        ),
                    )
                } else {
                    self.cursors[index].next().transpose()
                }
            })?;
            Ok(if self.stride_after.is_some() {
                head.map(|value| utc_occurrence(value.instant))
            } else {
                head
            })
        };
        let result = if
        // #[gamma::skip(cond.always_false, tag = "timeout", reason = "Forcing the full rescan for every UTC result exceeded the campaign time limit.")]
        self.ordered && self.budget.is_none() {
            merge_utc(
                next_rule,
                &mut self.last,
                self.set.start,
                self.origin,
                !self.set.all_utc,
                &mut self.rdates,
                &mut self.exdates,
            )
        } else {
            merge_next(
                next_rule,
                &mut self.last,
                self.zone,
                &iter::once(self.set.start).chain(self.set.rdates.iter()),
                &self.set.exdates.iter(),
                self.budget,
            )
        };
        match result {
            Ok(Some(v)) => Some(Ok(v)),
            Ok(None) => {
                self.done = true;
                None
            }
            Err(e) => {
                self.done = true;
                Some(Err(e))
            }
        }
    }
}

fn next_pending(
    count: usize,
    pending: &mut BinaryHeap<Reverse<(Timestamp, usize, CivilDateTime)>>,
    last: Option<Timestamp>,
    mut poll: impl FnMut(usize) -> Result<Option<Occurrence>, Error>,
) -> Result<Option<Occurrence>, Error> {
    if last.is_none() {
        // Heapify the preallocated buffer once, in linear time. Resolve in rule order.
        let mut entries = mem::take(pending).into_vec();
        for index in 0..count {
            if let Some(value) = poll(index)? {
                entries.push(Reverse((value.instant, index, value.local)));
            }
        }
        *pending = BinaryHeap::from(entries);
    }
    // Delay advancing equal heads until the next poll so errors and work charges stay lazy.
    while let Some(mut head) = pending.peek_mut() {
        let Reverse((instant, index, local)) = *head;
        if Some(instant) != last {
            return Ok(Some(Occurrence { local, instant }));
        }
        if let Some(value) = poll(index)? {
            *head = Reverse((value.instant, index, value.local));
        } else {
            // #[gamma::skip(stmt.delete_call, tag = "timeout", reason = "An exhausted rule left at the heap head is polled forever.")]
            PeekMut::pop(head);
        }
    }
    Ok(None)
}
impl<Z: TimeZoneResolver + ?Sized> FusedIterator for AllocSetCursor<'_, Z> {}

impl<'a, Z: TimeZoneResolver + ?Sized> AllocSetCursor<'a, Z> {
    /// Share one work budget across all rule and explicit-date streams.
    #[must_use]
    pub fn with_work_budget(mut self, budget: &'a super::WorkBudget) -> Self {
        self.budget = Some(budget);
        for cursor in &mut self.cursors {
            cursor.set_work_budget(budget);
        }

        self
    }
}

impl<Z: TimeZoneResolver + ?Sized> super::query::QueryCursor for AllocSetCursor<'_, Z> {
    fn seek_query(&mut self, after: Timestamp) {
        if let Some(lower) = &mut self.stride_after {
            *lower = after;
        }
        if self.set.all_utc && self.budget.is_none() {
            self.rdates = self.set.rdates.after(after).peekable();
            self.exdates = self.set.exdates.after(after).peekable();
        }
        for cursor in &mut self.cursors {
            cursor.seek(after);
        }
    }
    fn upper_query(&mut self, upper: Bound<Timestamp>) {
        for cursor in &mut self.cursors {
            cursor.set_upper_bound(upper);
        }
    }
}

/// Format a runtime-sized set for export or storage without copying it.
#[derive(Clone, Copy, Debug)]
pub struct AllocSetDescription<'a> {
    set: &'a AllocRecurrenceSet,
    tzid: Option<&'a str>,
}
impl fmt::Display for AllocSetDescription<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_property(f, "DTSTART", self.set.start, self.tzid)?;
        for rule in &self.set.rules {
            writeln!(f, "RRULE:{rule}")?;
        }
        for v in self.set.rdates.iter() {
            write_property(f, "RDATE", v, self.tzid)?;
        }
        for v in self.set.exdates.iter() {
            write_property(f, "EXDATE", v, self.tzid)?;
        }
        Ok(())
    }
}

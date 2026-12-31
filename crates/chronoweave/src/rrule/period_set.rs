use super::recurrence_set::explicit;
use super::{Error, Occurrence, Period, RecurrenceSet, SetCursor, TimeDomain};
use crate::core::{TimeZoneResolver, Timestamp};
use ::core::{fmt, iter::FusedIterator};

/// Attach end times to explicit recurrence dates for bookings or availability windows.
///
/// Each period start consumes an RDATE slot.
/// Exclusions remove the entire occurrence.
/// If starts resolve to the same instant, the first inserted period supplies the end time.
/// This also applies when a period coincides with a rule occurrence or DTSTART.
///
/// The set does not store its external timezone label and cannot implement Serde directly.
/// Enable `serde` and use `PeriodSpecification` to save its label and policies.
/// Each result inspects retained periods to preserve resolver-error ordering.
/// Unfolding uses one bounded buffer. Normal iteration does not allocate.
///
/// This example retains the end of a one-hour availability interval:
///
/// ```
/// use chronoweave::{
///     core::{CivilDateTime, Timestamp, Utc},
///     rrule::PeriodSet,
/// };
///
/// let set = PeriodSet::<0, 1>::parse(
///     "DTSTART:20240101T090000Z\nRDATE;VALUE=PERIOD:20240101T090000Z/PT1H",
///     None,
/// )?;
/// let first = set.cursor(&Utc)?.next().transpose()?.expect("availability interval");
/// let end = Timestamp(CivilDateTime::new(2024, 1, 1, 10, 0, 0)?.unix_seconds());
/// assert_eq!(first.end, Some(end));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PeriodSet<const R: usize = 4, const D: usize = 32> {
    set: RecurrenceSet<R, D>,
    periods: [Option<Period>; D],
}
impl<const R: usize, const D: usize> PeriodSet<R, D> {
    /// Add support for period end times to an existing recurrence set.
    #[must_use]
    pub const fn new(set: RecurrenceSet<R, D>) -> Self {
        Self {
            set,
            periods: [None; D],
        }
    }

    /// Import ordinary properties plus RDATE PERIOD lists, including folds.
    ///
    /// Folded input uses a 16 KiB buffer. Unfolded input has no byte limit.
    ///
    /// # Errors
    /// Rejects malformed periods, invalid timezone parameters, and buffer or set capacity overflow.
    pub fn parse(input: impl AsRef<str>, tzid: Option<&str>) -> Result<Self, Error> {
        let input = input.as_ref();
        if input.contains("\r\n ") || input.contains("\r\n\t") {
            Self::parse_with_buffer::<16384>(input, tzid)
        } else {
            Self::parse_unfolded(input, tzid)
        }
    }

    /// Import PERIOD properties with a caller-selected buffer capacity of `N` bytes.
    ///
    /// # Errors
    /// Returns `Capacity` for buffer or collection overflow.
    /// Other errors describe invalid properties, periods, or timezone labels.
    pub fn parse_with_buffer<const N: usize>(
        input: impl AsRef<str>,
        tzid: Option<&str>,
    ) -> Result<Self, Error> {
        super::recurrence_set::unfold::<N, _>(input.as_ref(), |text| {
            Self::parse_unfolded(text, tzid)
        })
    }

    /// Parse folded UTF-8 bytes, including folds inside a multi-byte character.
    ///
    /// # Errors
    /// Rejects invalid UTF-8, malformed periods, invalid labels, and buffer or set overflow.
    /// Folded input uses a 16 KiB buffer. Unfolded input has no byte limit.
    pub fn parse_bytes(input: impl AsRef<[u8]>, tzid: Option<&str>) -> Result<Self, Error> {
        super::recurrence_set::with_unfolded_bytes(input.as_ref(), |text| {
            Self::parse_unfolded(text, tzid)
        })
    }

    fn parse_unfolded(text: &str, tzid: Option<&str>) -> Result<Self, Error> {
        let mut set = Self::new(super::recurrence_set::parse_properties(
            text,
            tzid,
            RecurrenceSet::new,
            true,
        )?);
        for line in text.lines() {
            if let Some((values, domain)) =
                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The first pass validated the identical immutable lines with the same label.")]
                super::recurrence_set::period_line(line, tzid)?
            {
                for value in values.split(',') {
                    let period = Period::parse(value, domain)?;
                    if domain == TimeDomain::Zoned && period.start().domain != TimeDomain::Zoned {
                        return Err(Error::DomainMismatch);
                    }
                    set.add_period(period)?;
                }
            }
        }
        Ok(set)
    }

    /// Format properties for export and retain explicit end times or durations.
    ///
    /// # Errors
    /// Returns the same timezone-label errors as [`RecurrenceSet::format`].
    pub fn format<'a>(
        &'a self,
        tzid: Option<&'a str>,
    ) -> Result<PeriodSetDescription<'a, R, D>, Error> {
        self.validate_periods()?;
        self.set.format(tzid)?;
        Ok(PeriodSetDescription { set: self, tzid })
    }

    fn validate_periods(&self) -> Result<(), Error> {
        if self
            .periods
            .iter()
            .flatten()
            .any(|period| !self.set.contains_rdate(period.start()))
        {
            return Err(Error::DomainMismatch);
        }
        Ok(())
    }

    /// Export RFC 5545 PERIOD content with CRLF endings and 75-octet folding.
    ///
    /// # Errors
    /// Returns the same consistency and label errors as [`Self::format`].
    pub fn format_rfc<'a>(
        &'a self,
        tzid: Option<&'a str>,
    ) -> Result<super::ContentLines<PeriodSetDescription<'a, R, D>>, Error> {
        self.format(tzid).map(super::ContentLines::new)
    }
}

/// Borrowed canonical output including RDATE PERIOD properties.
#[derive(Clone, Copy, Debug)]
pub struct PeriodSetDescription<'a, const R: usize, const D: usize> {
    set: &'a PeriodSet<R, D>,
    tzid: Option<&'a str>,
}
impl<const R: usize, const D: usize> fmt::Display for PeriodSetDescription<'_, R, D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}",
            self.set
                .set
                .format(self.tzid)
                .expect("immutable timezone label validated when the formatter was constructed")
        )?;
        for period in self.set.periods.iter().flatten() {
            f.write_str("RDATE;VALUE=PERIOD")?;
            if period.start().domain == TimeDomain::Zoned {
                let label = self.tzid.expect("the zoned formatter validated its label");
                if label.contains(
                    // #[gamma::skip(collection.reverse_array, tag = "equivalent", reason = "Delimiter alternatives are an unordered set.")]
                    [':', ';', ','],
                ) {
                    write!(f, ";TZID=\"{label}\"")?;
                } else {
                    write!(f, ";TZID={label}")?;
                }
            }
            writeln!(f, ":{period}")?;
        }
        Ok(())
    }
}
impl<const R: usize, const D: usize> PeriodSet<R, D> {
    /// Add a period. Repeated identical periods are deduplicated.
    ///
    /// # Errors
    /// Rejects date/domain mixtures and either storage capacity overflow.
    pub fn add_period(&mut self, period: Period) -> Result<&mut Self, Error> {
        if self.periods.contains(&Some(period)) {
            return Ok(self);
        }
        let index = self
            .periods
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        self.set.add_rdate_value(period.start())?;
        self.periods[index] = Some(period);
        Ok(self)
    }
    /// Access the instant set to add rules and exclusions.
    ///
    /// Replacing the set must retain every period's tagged RDATE start.
    /// Otherwise [`Self::format`] and [`Self::cursor`] return `DomainMismatch`.
    pub const fn set_mut(&mut self) -> &mut RecurrenceSet<R, D> {
        &mut self.set
    }
    /// Borrow the unchanged instant-only representation.
    #[must_use]
    pub const fn set(&self) -> &RecurrenceSet<R, D> {
        &self.set
    }
    /// Iterate over occurrences with optional UTC end times, without allocating.
    ///
    /// # Errors
    /// Returns the same construction errors as [`RecurrenceSet::cursor`].
    /// Iteration returns endpoint failures once, then stops.
    pub fn cursor<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        zone: &'a Z,
    ) -> Result<PeriodCursor<'a, Z, R, D>, Error> {
        self.validate_periods()?;
        Ok(PeriodCursor {
            cursor: self.set.cursor(zone)?,
            periods: &self.periods,
            zone,
            done: false,
        })
    }
}
/// A recurrence occurrence with an optional UTC end time.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PeriodOccurrence {
    /// The occurrence's local clock reading and UTC instant.
    pub occurrence: Occurrence,
    /// Resolved end, or none for an ordinary recurrence instant.
    pub end: Option<Timestamp>,
}
/// Iterate over recurrence occurrences and their optional UTC end times.
///
/// The cursor does not allocate and stops after exhaustion or its first error.
pub struct PeriodCursor<'a, Z: TimeZoneResolver + ?Sized, const R: usize, const D: usize> {
    cursor: SetCursor<'a, Z, R, D>,
    periods: &'a [Option<Period>; D],
    zone: &'a Z,
    done: bool,
}
impl<Z: TimeZoneResolver + ?Sized, const R: usize, const D: usize> fmt::Debug
    for PeriodCursor<'_, Z, R, D>
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeriodCursor")
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}
impl<Z: TimeZoneResolver + ?Sized, const R: usize, const D: usize> Iterator
    for PeriodCursor<'_, Z, R, D>
{
    type Item = Result<PeriodOccurrence, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let result = (|| {
            let Some(occurrence) = self.cursor.next().transpose()? else {
                return Ok(None);
            };
            let mut end = None;
            for period in self.periods.iter().flatten() {
                if explicit(period.start(), self.zone)?.instant == occurrence.instant {
                    end = Some(period.resolve(self.zone)?.1);
                    break;
                }
            }
            Ok(Some(PeriodOccurrence { occurrence, end }))
        })();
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
impl<Z: TimeZoneResolver + ?Sized, const R: usize, const D: usize> FusedIterator
    for PeriodCursor<'_, Z, R, D>
{
}

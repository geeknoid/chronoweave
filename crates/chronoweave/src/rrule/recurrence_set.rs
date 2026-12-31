use crate::core::{
    CivilDateTime, GapPolicy, ParseField, Policies, ResolveError, TimeZoneResolver, Timestamp,
    input_offset, valid_time_zone_label,
};
use ::core::{fmt, iter, ops::Bound, str};

use super::cursor::{bounds, validate_start};
use super::rule::parse_date_value;
use super::{Cursor, Error, Occurrence, Rule, Start, TimeDomain};
#[cfg(feature = "simd")]
use chronoweaver_simd::find_fold;

#[cfg(not(feature = "simd"))]
fn find_fold(input: &[u8]) -> Option<usize> {
    input
        .windows(3)
        .position(|w| matches!(w, b"\r\n " | b"\r\n\t"))
}

/// Combine recurrence rules and explicit dates, then remove excluded dates.
///
/// `R` limits the number of RRULEs.
/// `D` separately limits the number of RDATEs and EXDATEs.
/// DTSTART does not consume either capacity.
/// Iteration returns unique UTC instants without allocating.
///
/// This example includes an extra date and excludes the second daily occurrence:
///
/// ```
/// use chronoweave::{core::Utc, rrule::RecurrenceSet};
/// let set = RecurrenceSet::<1, 2>::parse(
///     "DTSTART:20240101T100000Z\n\
///      RRULE:FREQ=DAILY;COUNT=3\n\
///      RDATE:20240105T100000Z\n\
///      EXDATE:20240102T100000Z",
///     None,
/// )?;
/// let days: Result<Vec<_>, _> = set.cursor(&Utc)?
///     .map(|value| value.map(|occurrence| occurrence.local.day()))
///     .collect();
/// assert_eq!(days?, [1, 3, 5]);
/// # Ok::<(), chronoweave::rrule::Error>(())
/// ```
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct RecurrenceSet<const R: usize = 4, const D: usize = 32> {
    start: Start,
    rules: [Option<Rule>; R],
    rdates: [Option<Start>; D],
    exdates: [Option<Start>; D],
}

impl<const R: usize, const D: usize> RecurrenceSet<R, D> {
    /// Create a set that includes DTSTART.
    ///
    /// # Errors
    /// Returns an error if a DATE start is not midnight.
    pub fn new(start: Start) -> Result<Self, Error> {
        validate_start(start)?;
        Ok(Self {
            start,
            rules: [None; R],
            rdates: [None; D],
            exdates: [None; D],
        })
    }

    /// DTSTART and its explicit value domain.
    #[must_use]
    pub const fn start(&self) -> Start {
        self.start
    }

    #[cfg(feature = "periods")]
    pub(super) fn contains_rdate(&self, value: Start) -> bool {
        self.rdates.contains(&Some(value))
    }

    /// Add an independent RRULE. Its COUNT is unaffected by set exclusions.
    ///
    /// # Errors
    /// Returns an error when the rule capacity is full.
    /// Cursor construction rejects inconsistent time domains.
    pub fn add_rule(&mut self, rule: Rule) -> Result<&mut Self, Error> {
        let slot = self
            .rules
            .iter_mut()
            .find(|r| r.is_none())
            .ok_or(Error::Capacity)?;
        *slot = Some(rule);
        Ok(self)
    }

    /// Add an explicit inclusion in the same civil domain as DTSTART.
    ///
    /// # Errors
    /// Returns an error for capacity overflow or non-midnight DATE values.
    pub fn add_rdate(&mut self, date: CivilDateTime) -> Result<&mut Self, Error> {
        self.add_rdate_value(Start::new(date, self.start.domain))
    }

    /// Add a tagged inclusion, such as a UTC RDATE for a zoned DTSTART.
    ///
    /// # Errors
    /// Rejects DATE/DATE-TIME mixtures, invalid DATE values, and capacity overflow.
    pub fn add_rdate_value(&mut self, date: Start) -> Result<&mut Self, Error> {
        self.validate_value(date)?;
        insert(&mut self.rdates, date)?;
        Ok(self)
    }

    /// Exclude an occurrence, including DTSTART, in DTSTART's civil domain.
    ///
    /// # Errors
    /// Returns an error for capacity overflow or non-midnight DATE values.
    pub fn add_exdate(&mut self, date: CivilDateTime) -> Result<&mut Self, Error> {
        self.add_exdate_value(Start::new(date, self.start.domain))
    }

    /// Add a tagged exclusion, such as a UTC EXDATE for a zoned DTSTART.
    ///
    /// # Errors
    /// Rejects DATE/DATE-TIME mixtures, invalid DATE values, and capacity overflow.
    pub fn add_exdate_value(&mut self, date: Start) -> Result<&mut Self, Error> {
        self.validate_value(date)?;
        insert(&mut self.exdates, date)?;
        Ok(self)
    }

    fn validate_value(&self, date: Start) -> Result<(), Error> {
        validate_start(date)?;
        if (date.domain == TimeDomain::Date) != (self.start.domain == TimeDomain::Date) {
            return Err(Error::DomainMismatch);
        }
        Ok(())
    }

    /// Parse only DTSTART, RRULE, RDATE, and EXDATE content lines.
    ///
    /// `tzid` is the exact identifier bound to the resolver passed to `cursor`.
    /// All zoned lines must explicitly use this same identifier. UTC values
    /// must not use TZID. DATE and DATE-TIME values cannot be mixed. A zoned
    /// DTSTART can use UTC RDATE/EXDATE values. One DTSTART is required.
    ///
    /// CRLF and LF are accepted. CRLF-space/tab folds use a 16 KiB construction
    /// buffer; `parse_folded` allows an explicit capacity. Unfolded input does
    /// not use that buffer.
    /// The parser rejects documents, PERIOD values, duplicate domain parameters, and unknown properties.
    /// Unrecognized IANA and extension parameters are validated, then ignored.
    /// Use the optional `PeriodSet` adapter for PERIOD values.
    ///
    /// # Errors
    /// Returns an error for syntax, unsupported forms, conflicting domains,
    /// inconsistent TZIDs or exceeded fixed capacities.
    pub fn parse(input: impl AsRef<str>, tzid: Option<&str>) -> Result<Self, Error> {
        parse_into(input.as_ref(), tzid, Self::new)
    }

    /// Parse folded content with an explicit stack-buffer capacity in bytes.
    ///
    /// # Errors
    /// Returns `Capacity` if the unfolded input exceeds `N`, and ordinary import
    /// errors otherwise. Unfolded `parse` input does not use this buffer.
    pub fn parse_folded<const N: usize>(
        input: impl AsRef<str>,
        tzid: Option<&str>,
    ) -> Result<Self, Error> {
        unfold::<N, _>(input.as_ref(), |text| {
            parse_unfolded_into(text, tzid, Self::new)
        })
    }

    /// Parse bytes after removing content-line folds, including folds within UTF-8 characters.
    ///
    /// # Errors
    /// Rejects invalid UTF-8 after unfolding and the same invalid properties as [`Self::parse`].
    /// Folded input uses a 16 KiB buffer.
    pub fn parse_bytes(input: impl AsRef<[u8]>, tzid: Option<&str>) -> Result<Self, Error> {
        parse_bytes_into(input.as_ref(), tzid, Self::new)
    }

    /// Parse folded bytes with `N` bytes of stack storage.
    ///
    /// # Errors
    /// Rejects invalid UTF-8, invalid properties, and buffer or set capacity overflow.
    pub fn parse_folded_bytes<const N: usize>(
        input: impl AsRef<[u8]>,
        tzid: Option<&str>,
    ) -> Result<Self, Error> {
        unfold_bytes::<N, _>(input.as_ref(), |text| {
            parse_unfolded_into(text, tzid, Self::new)
        })
    }

    /// Format canonical properties for export or storage with the caller's timezone label.
    ///
    /// Zoned values require a nonempty UTF-8 label without quotes or ASCII control characters.
    /// The formatter quotes labels containing delimiters and does not invent
    /// timezone identifiers. Rules and dates preserve their value domains.
    ///
    /// The formatter borrows the set. Use `to_string()` if you need owned text, which allocates.
    ///
    /// ```
    /// use chronoweave::{core::Utc, rrule::RecurrenceSet};
    ///
    /// let set = RecurrenceSet::<1, 2>::parse(
    ///     "DTSTART:20240101T090000Z\nRRULE:FREQ=DAILY;COUNT=3",
    ///     None,
    /// )?;
    /// let text = set.format(None)?.to_string();
    /// let restored = RecurrenceSet::<1, 2>::parse(&text, None)?;
    /// assert_eq!(
    ///     set.cursor(&Utc)?.collect::<Vec<_>>(),
    ///     restored.cursor(&Utc)?.collect::<Vec<_>>(),
    /// );
    /// # Ok::<(), chronoweave::rrule::Error>(())
    /// ```
    ///
    /// # Errors
    /// Returns `DomainMismatch` for a missing label on zoned values or an invalid supplied label.
    pub fn format<'a>(&'a self, tzid: Option<&'a str>) -> Result<SetDescription<'a, R, D>, Error> {
        validate_label(
            tzid,
            self.start.domain == TimeDomain::Zoned
                || self
                    .rdates
                    .iter()
                    .chain(&self.exdates)
                    .flatten()
                    .any(|v| v.domain == TimeDomain::Zoned),
        )?;
        Ok(SetDescription { set: self, tzid })
    }

    /// Export RFC 5545 content with CRLF endings and UTF-8-safe, 75-octet folding.
    ///
    /// # Errors
    /// Returns the same label validation errors as [`Self::format`].
    pub fn format_rfc<'a>(
        &'a self,
        tzid: Option<&'a str>,
    ) -> Result<super::ContentLines<SetDescription<'a, R, D>>, Error> {
        self.format(tzid).map(super::ContentLines::new)
    }

    /// Iterate over unique UTC occurrences after applying additions and exclusions.
    ///
    /// Explicit DTSTART and RDATE values use RFC earlier folds and the pre-gap
    /// offset for nonexistent local times (shift-forward resolution). Generated
    /// RRULE values instead skip gaps, except a matching explicit DTSTART, which
    /// consumes COUNT once. Exclusions never increase a rule's COUNT.
    ///
    /// # Errors
    /// Rejects inconsistent rule domains or resolver bounds.
    /// Iteration returns backend failures once, then stops.
    #[expect(
        clippy::inline_always,
        reason = "Build the fixed-capacity cursor array directly in the caller's storage."
    )]
    #[inline(always)]
    pub fn cursor<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        zone: &'a Z,
    ) -> Result<SetCursor<'a, Z, R, D>, Error> {
        if let Some(Some(first)) = self.rules.first() {
            first.validate_domain(self.start)?;
        }
        let bounds = bounds(self.start, zone)?;
        let ordered = if self.start.domain == TimeDomain::Utc {
            FixedDates(&self.rdates)
                .chain(FixedDates(&self.exdates))
                .all(|date| date.domain == TimeDomain::Utc)
        } else {
            zone.guarantees_utc()
        };
        let mut streams = None;
        let mut repeats = None;
        if let Some(Some(first)) = self.rules.first() {
            if ordered && bounds == (0, 0) {
                repeats = self.common_stride(first);
            }
            if repeats.is_none() {
                let slots = streams.insert(RuleStreams::new());
                self.init_rules(zone, bounds, &mut slots.cursors)?;
            }
        }
        Ok(SetCursor {
            set: self,
            zone,
            streams,
            repeats,
            rdates: FixedDates(&self.rdates),
            exdates: FixedDates(&self.exdates),
            next_date: Some(self.start.local),
            ordered,
            last: None,
            done: false,
            budget: None,
        })
    }

    // Counted streams with the same origin and stride are prefixes of the longest.
    fn common_stride(&self, first: &Rule) -> Option<(i64, u32)> {
        let stride = first.utc_stride()?;
        let mut count = first.count?;
        // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "Rechecking the validated first stride and taking its maximum with itself changes nothing.")]
        for rule in self.rules.iter().skip(1).map_while(Option::as_ref) {
            if rule.utc_stride()? != stride || rule.validate_domain(self.start).is_err() {
                return None;
            }
            count = count.max(rule.count?);
        }
        Some((stride, count))
    }

    // Keep the rule engine's setup out of explicit-date-only cursors.
    #[inline(never)]
    fn init_rules<'a, Z: TimeZoneResolver + ?Sized>(
        &'a self,
        zone: &'a Z,
        bounds: (i32, i32),
        slots: &mut [Option<Cursor<'a, Z, &'a Rule>>; R],
    ) -> Result<(), Error> {
        for (index, (slot, rule)) in slots.iter_mut().zip(&self.rules).enumerate() {
            // #[gamma::skip(loop.break_to_continue, tag = "equivalent", reason = "The occupied rule slots are a contiguous prefix; all remaining slots are empty.")]
            let Some(rule) = rule else { break };
            // #[gamma::skip(cond.always_true, tag = "equivalent", reason = "The first rule was already validated before checking resolver bounds.")]
            if index != 0 {
                rule.validate_domain(self.start)?;
            }
            *slot = Some(Cursor::from_validated(&rule, self.start, zone, bounds));
        }
        Ok(())
    }
}

pub(super) trait SetStorage {
    fn rule(&mut self, rule: &Rule) -> Result<(), Error>;
    fn inclusion(&mut self, date: Start) -> Result<(), Error>;
    fn exclusion(&mut self, date: Start) -> Result<(), Error>;
}
impl<const R: usize, const D: usize> SetStorage for RecurrenceSet<R, D> {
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

pub(super) fn parse_into<S: SetStorage>(
    input: &str,
    tzid: Option<&str>,
    make: impl FnOnce(Start) -> Result<S, Error>,
) -> Result<S, Error> {
    // #[gamma::skip(logical.and_remove_left, tag = "equivalent", reason = "A fold requires a carriage return, so searching without the prefilter yields the same answer.")]
    if input.contains('\r') && find_fold(input.as_bytes()).is_some() {
        return unfold::<16384, _>(input, |text| parse_unfolded_into(text, tzid, make));
    }
    parse_unfolded_into(input, tzid, make)
}

pub(super) fn parse_bytes_into<S: SetStorage>(
    input: &[u8],
    tzid: Option<&str>,
    make: impl FnOnce(Start) -> Result<S, Error>,
) -> Result<S, Error> {
    with_unfolded_bytes(input, |text| parse_unfolded_into(text, tzid, make))
}

pub(super) fn with_unfolded_bytes<T>(
    input: &[u8],
    parse: impl FnOnce(&str) -> Result<T, Error>,
) -> Result<T, Error> {
    if find_fold(input).is_some() {
        unfold_bytes::<16384, _>(input, parse)
    } else {
        let text = str::from_utf8(input)
            .map_err(|error| Error::InvalidRule.at(ParseField::Property, error.valid_up_to()))?;
        parse(text)
    }
}

fn parse_unfolded_into<S: SetStorage>(
    input: &str,
    tzid: Option<&str>,
    make: impl FnOnce(Start) -> Result<S, Error>,
) -> Result<S, Error> {
    parse_properties(input, tzid, make, false)
}

struct Properties<'a> {
    start: Start,
    first: Option<(&'a str, ContentLine<'a>)>,
    remaining: str::Lines<'a>,
}

fn parse_start<'a>(
    input: &'a str,
    tzid: Option<&str>,
    allow_periods: bool,
) -> Result<Properties<'a>, Error> {
    validate_label(tzid, false).map_err(|error| error.at(ParseField::TimeZone, 0))?;
    let mut start = None;
    let mut first = None;
    let mut remaining = "".lines();
    let mut lines = input.lines();
    while let Some(raw) = lines.next() {
        let line = content_line_kind(raw, tzid, allow_periods).map_err(|error| {
            error.at(
                if error.kind() == super::ErrorKind::DomainMismatch {
                    ParseField::TimeZone
                } else {
                    content_field(raw)
                },
                input_offset(input, raw),
            )
        })?;
        if line.kind == ContentValue::Period {
            if !line.name.eq_ignore_ascii_case("RDATE") {
                return Err(Error::Unsupported.at(content_field(raw), input_offset(input, raw)));
            }
            // #[gamma::skip(loop.delete_continue, tag = "equivalent", reason = "Only RDATE reaches this point and the remaining check handles only DTSTART.")]
            continue;
        }
        if line.name.eq_ignore_ascii_case("DTSTART") {
            if start.is_some() {
                return Err(Error::InvalidRule.at(ParseField::DtStart, input_offset(input, raw)));
            }
            start =
                Some(line.date(line.value).map_err(|error| {
                    error.at(ParseField::DtStart, input_offset(input, line.value))
                })?);
        } else if first.is_none() {
            // Reuse the parsed header even for a long list of dates.
            first = Some((raw, line));
            remaining = lines.clone();
        }
    }
    Ok(Properties {
        start: start.ok_or(Error::InvalidRule.at(ParseField::DtStart, 0))?,
        first,
        remaining,
    })
}

pub(super) fn parse_properties<S: SetStorage>(
    input: &str,
    tzid: Option<&str>,
    make: impl FnOnce(Start) -> Result<S, Error>,
    allow_periods: bool,
) -> Result<S, Error> {
    let Properties {
        start,
        first,
        remaining,
    } = parse_start(input, tzid, allow_periods)?;
    // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "ContentLine::date already validates DATE midnight and every civil datetime before constructing Start.")]
    let mut set = make(start)?;
    let rest =
        remaining.map(|raw| content_line_kind(raw, tzid, allow_periods).map(|line| (raw, line)));
    for property in first.into_iter().map(Ok).chain(rest) {
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The first pass validated these identical lines with the same immutable timezone identifier.")]
        let (raw, line) = property?;
        if line.kind == ContentValue::Period || line.name.eq_ignore_ascii_case("DTSTART") {
            continue;
        }
        if line.name.eq_ignore_ascii_case("RRULE") {
            if line.has_parameters {
                return Err(Error::Unsupported.at(ParseField::Property, input_offset(input, raw)));
            }
            let rule = Rule::parse(line.value)
                .map_err(|error| error.shifted(input_offset(input, line.value)))?;
            set.rule(&rule)
                .map_err(|error| error.at(ParseField::Property, input_offset(input, raw)))?;
        } else if line.name.eq_ignore_ascii_case("RDATE")
            || line.name.eq_ignore_ascii_case("EXDATE")
        {
            let inclusion = line.name.eq_ignore_ascii_case("RDATE");
            let field = if inclusion {
                ParseField::Rdate
            } else {
                ParseField::Exdate
            };
            for value in line.value.split(',') {
                let date = line
                    .date(value)
                    .map_err(|error| error.at(field, input_offset(input, value)))?;
                if inclusion {
                    set.inclusion(date)
                        .map_err(|error| error.at(field, input_offset(input, value)))?;
                } else {
                    set.exclusion(date)
                        .map_err(|error| error.at(field, input_offset(input, value)))?;
                }
            }
        } else {
            return Err(Error::Unsupported.at(ParseField::Property, input_offset(input, raw)));
        }
    }
    Ok(set)
}

pub(super) fn unfold<const N: usize, O>(
    input: &str,
    parse: impl FnOnce(&str) -> Result<O, Error>,
) -> Result<O, Error> {
    unfold_bytes::<N, O>(input.as_bytes(), parse)
}

fn unfold_bytes<const N: usize, O>(
    bytes: &[u8],
    parse: impl FnOnce(&str) -> Result<O, Error>,
) -> Result<O, Error> {
    let mut buffer = [
        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Only the overwritten prefix of this unfolding buffer is read.")]
        0; N];
    let mut remaining = bytes;
    let mut write = 0;
    loop {
        let fold = find_fold(remaining);
        let count = fold.unwrap_or(remaining.len());
        let end = write + count;
        buffer
            .get_mut(write..end)
            .ok_or(Error::Capacity)?
            .copy_from_slice(&remaining[..count]);
        write = end;
        if fold.is_none() {
            break;
        }
        // #[gamma::skip(literal.int_to_zero, tag = "timeout", reason = "Skipping zero fold bytes leaves the same CRLF at the start of every subsequent pass.")]
        remaining = &remaining[count + 3..];
    }
    let text = str::from_utf8(&buffer[..write])
        .map_err(|error| Error::InvalidRule.at(ParseField::Property, error.valid_up_to()))?;
    parse(text)
}

fn content_field(raw: &str) -> ParseField {
    let name = raw
        .split(
            // #[gamma::skip(collection.reverse_array, tag = "equivalent", reason = "Delimiter alternatives are an unordered set.")]
            [';', ':'],
        )
        .next()
        .unwrap_or_default();
    if name.eq_ignore_ascii_case("DTSTART") {
        ParseField::DtStart
    } else if name.eq_ignore_ascii_case("RDATE") {
        ParseField::Rdate
    } else if name.eq_ignore_ascii_case("EXDATE") {
        ParseField::Exdate
    } else {
        ParseField::Property
    }
}

pub(super) fn validate_label(tzid: Option<&str>, required: bool) -> Result<(), Error> {
    if required && tzid.is_none() || tzid.is_some_and(|label| !valid_time_zone_label(label)) {
        return Err(Error::DomainMismatch);
    }
    Ok(())
}

pub(super) fn write_property(
    w: &mut impl fmt::Write,
    name: &str,
    value: Start,
    tzid: Option<&str>,
) -> fmt::Result {
    w.write_str(name)?;
    match value.domain {
        TimeDomain::Date => w.write_str(";VALUE=DATE")?,
        TimeDomain::Zoned => {
            let label = tzid.expect("the zoned formatter already validated its label");
            if label.contains(
                // #[gamma::skip(collection.reverse_array, tag = "equivalent", reason = "Delimiter alternatives are an unordered set.")]
                [':', ';', ','],
            ) {
                write!(w, ";TZID=\"{label}\"")?;
            } else {
                write!(w, ";TZID={label}")?;
            }
        }
        _ => {}
    }
    w.write_char(':')?;
    super::format::write_date(w, value)?;
    w.write_char('\n')
}

/// Format recurrence properties with the timezone label supplied by the caller.
#[derive(Clone, Copy, Debug)]
pub struct SetDescription<'a, const R: usize, const D: usize> {
    set: &'a RecurrenceSet<R, D>,
    tzid: Option<&'a str>,
}
impl<const R: usize, const D: usize> fmt::Display for SetDescription<'_, R, D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_property(f, "DTSTART", self.set.start, self.tzid)?;
        for rule in self.set.rules.iter().flatten() {
            writeln!(f, "RRULE:{rule}")?;
        }
        for value in self.set.rdates.iter().flatten() {
            write_property(f, "RDATE", *value, self.tzid)?;
        }
        for value in self.set.exdates.iter().flatten() {
            write_property(f, "EXDATE", *value, self.tzid)?;
        }
        Ok(())
    }
}
fn insert<const D: usize>(dates: &mut [Option<Start>; D], date: Start) -> Result<(), Error> {
    // Occupied slots are a sorted prefix. Only equal local readings can
    // duplicate the new value, and their domain insertion order is stable.
    let empty = dates.partition_point(Option::is_some);
    // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "The sorted fallback finds the same free tail slot for increasing keys.")]
    if empty != D &&
        // #[gamma::skip(logical.or_remove_right, arith.sub_to_div, literal.int_decrement, tag = "equivalent", reason = "Checking the vacant slot instead of its predecessor only disables the append shortcut.")]
        (empty == 0 || dates[empty - 1].is_some_and(|d| d.local < date.local))
    {
        dates[empty] = Some(date);
        return Ok(());
    }
    let position = dates[..empty].partition_point(|v| v.is_some_and(|d| d.local <= date.local));
    if dates[..position]
        .iter()
        .rev()
        .map_while(Option::as_ref)
        .take_while(|d| d.local == date.local)
        .any(|d| *d == date)
    {
        return Ok(());
    }
    if empty == D {
        return Err(Error::Capacity);
    }
    dates.copy_within(position..empty, position + 1);
    dates[position] = Some(date);
    Ok(())
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ContentValue {
    DateTime,
    Period,
}

struct ContentLine<'a> {
    name: &'a str,
    value: &'a str,
    date_only: bool,
    zoned: bool,
    has_parameters: bool,
    kind: ContentValue,
}

impl ContentLine<'_> {
    fn date(&self, value: &str) -> Result<Start, Error> {
        if
        // #[gamma::skip(logical.or_remove_left, tag = "equivalent", reason = "Ordinary parsing rejects PERIOD before date conversion, and period-set parsing intercepts those lines before this method.")]
        self.kind == ContentValue::Period || value.contains('/') {
            return Err(Error::Unsupported);
        }
        let mut start = parse_date_value(value)?;
        if self.date_only != (start.domain == TimeDomain::Date) {
            return Err(Error::DomainMismatch);
        }
        if self.zoned {
            if start.domain != TimeDomain::Floating {
                return Err(Error::DomainMismatch);
            }
            start.domain = TimeDomain::Zoned;
        }
        Ok(start)
    }
}

#[cfg(test)]
fn content_line<'a>(raw: &'a str, expected_tzid: Option<&str>) -> Result<ContentLine<'a>, Error> {
    content_line_kind(raw, expected_tzid, false)
}

fn content_line_kind<'a>(
    raw: &'a str,
    expected_tzid: Option<&str>,
    allow_period: bool,
) -> Result<ContentLine<'a>, Error> {
    if matches!(raw.as_bytes().first(), None | Some(b' ' | b'\t')) || raw.contains('\r') {
        return Err(Error::Unsupported);
    }
    let (head, value) = split_once_quoted(raw, ':')?;
    if value.is_empty() || !value.is_ascii() {
        return Err(Error::InvalidRule);
    }
    // #[gamma::skip(literal.str_to_xyzzy, tag = "equivalent", reason = "The fallback parameter cannot start with the TZID prefix.")]
    let (name, parameter) = head.split_once(';').unwrap_or((head, ""));
    let zoned = parameter.strip_prefix("TZID=").is_some_and(|label| {
        expected_tzid == Some(label) && !label.contains(';') && valid_time_zone_label(label)
    });
    // #[gamma::skip(cond.always_false, logical.or_remove_left, logical.or_remove_right, logical.or_to_and, tag = "equivalent", reason = "The parameter parser accepts the same bare and simple zoned headers.")]
    if name.is_ascii() && (name.len() == head.len() || zoned) {
        return Ok(ContentLine {
            name,
            value,
            date_only: false,
            zoned,
            has_parameters: zoned,
            kind: ContentValue::DateTime,
        });
    }
    let mut rest = Some(head);
    let mut parts = iter::from_fn(|| {
        let raw = rest.take()?;
        if let Ok((part, tail)) = split_once_quoted(raw, ';') {
            rest = Some(tail);
            Some(part)
        } else {
            Some(raw)
        }
    });
    let name = parts.next().unwrap_or_default();
    if !name.is_ascii() {
        return Err(Error::InvalidRule);
    }
    let mut date_only = false;
    let mut zoned = false;
    let mut has_value = false;
    let mut has_parameters = false;
    let mut period = false;
    for parameter in parts {
        let (key, value) = parameter.split_once('=').ok_or(Error::InvalidRule)?;
        if !key.eq_ignore_ascii_case("VALUE") && !key.eq_ignore_ascii_case("TZID") {
            validate_other_parameter(key, value)?;
            continue;
        }
        has_parameters = true;
        if
        // #[gamma::skip(logical.or_remove_left, tag = "equivalent", reason = "Only keys already equal to the ASCII strings VALUE or TZID reach this branch.")]
        !key.is_ascii() || (!key.eq_ignore_ascii_case("TZID") && !value.is_ascii()) {
            return Err(Error::InvalidRule);
        }
        let value = if let Some(quoted) = value.strip_prefix('"') {
            let inner = quoted.strip_suffix('"').ok_or(Error::InvalidRule)?;
            if inner.contains('"') {
                return Err(Error::InvalidRule);
            }
            inner
        } else {
            if value.contains('"') {
                return Err(Error::InvalidRule);
            }

            value
        };
        if key.eq_ignore_ascii_case("VALUE") {
            if has_value {
                return Err(Error::InvalidRule);
            }
            has_value = true;
            if value.eq_ignore_ascii_case("DATE") {
                date_only = true;
            } else if allow_period && value.eq_ignore_ascii_case("PERIOD") {
                period = true;
            } else if !value.eq_ignore_ascii_case("DATE-TIME") {
                return Err(Error::Unsupported);
            }
        } else {
            if zoned {
                return Err(Error::InvalidRule);
            }
            if expected_tzid != Some(value) || !valid_time_zone_label(value) {
                return Err(Error::DomainMismatch);
            }
            zoned = true;
        }
    }
    Ok(ContentLine {
        name,
        value,
        date_only,
        zoned,
        has_parameters,
        kind: if period {
            ContentValue::Period
        } else {
            ContentValue::DateTime
        },
    })
}

fn validate_other_parameter(key: &str, value: &str) -> Result<(), Error> {
    if key.is_empty()
        || !key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(Error::InvalidRule);
    }
    let mut quoted = false;
    let mut first = true;
    let mut closed = false;
    for ch in value.chars() {
        match ch {
            '"' if quoted => {
                quoted =
                    // #[gamma::skip(assign_value.default, tag = "equivalent", reason = "The default bool value is false.")]
                    false;
                closed = true;
            }
            '"' if
                // #[gamma::skip(logical.and_remove_right, tag = "equivalent", reason = "With the normal opening assignment, closing a quote leaves first false until a comma resets closed.")]
                first && !closed => {
                quoted = true;
                // #[gamma::skip(stmt.delete_assign, tag = "equivalent", reason = "While quoted, the closing-quote guard wins; after closing, closed rejects reopening until a comma resets both flags.")]
                first =
                    // #[gamma::skip(assign_value.default, literal.bool_flip, tag = "equivalent", reason = "Default is false; keeping first true is harmless because quoted and closed guards prevent reopening until a comma resets both flags.")]
                    false;
            }
            ',' if
                // #[gamma::skip(match_guard.always_true, tag = "equivalent", reason = "Inside quotes the comma only changes first and closed; quoted stays true and the closing quote restores closed before those flags matter.")]
                !quoted => {
                first = true;
                closed =
                    // #[gamma::skip(assign_value.default, tag = "equivalent", reason = "The default bool value is false.")]
                    false;
            }
            '"' => return Err(Error::InvalidRule),
            ':' | ';' if !quoted => return Err(Error::InvalidRule),
            _ if closed || ch.is_ascii_control() && ch != '\t' => return Err(Error::InvalidRule),
            _ => first =
                // #[gamma::skip(assign_value.default, tag = "equivalent", reason = "The default bool value is false.")]
                false,
        }
    }
    if quoted {
        Err(Error::InvalidRule)
    } else {
        Ok(())
    }
}

struct FixedDates<'a>(&'a [Option<Start>]);

pub(super) trait OrderedDates: Iterator<Item = Start> {
    fn peek(&mut self) -> Option<&Start>;

    fn next_if(&mut self, accept: impl FnOnce(&Start) -> bool) -> Option<Start> {
        if self.peek().is_some_and(accept) {
            self.next()
        } else {
            None
        }
    }
}

#[cfg(feature = "alloc")]
impl<I: Iterator<Item = Start>> OrderedDates for iter::Peekable<I> {
    fn peek(&mut self) -> Option<&Start> {
        Self::peek(self)
    }
}

impl OrderedDates for FixedDates<'_> {
    fn peek(&mut self) -> Option<&Start> {
        self.0.first()?.as_ref()
    }
}

impl Iterator for FixedDates<'_> {
    type Item = Start;

    fn next(&mut self) -> Option<Start> {
        let (value, tail) = self.0.split_first()?;
        // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Date iteration stalled without consuming the head.")]
        self.0 = tail;
        *value
    }
}

/// Iterate over unique UTC occurrences from a fixed-capacity recurrence set.
///
/// The cursor does not allocate and stops after exhaustion or its first error.
pub struct SetCursor<'a, Z: TimeZoneResolver + ?Sized, const R: usize, const D: usize> {
    set: &'a RecurrenceSet<R, D>,
    zone: &'a Z,
    streams: Option<RuleStreams<'a, Z, R>>,
    repeats: Option<(i64, u32)>,
    rdates: FixedDates<'a>,
    exdates: FixedDates<'a>,
    next_date: Option<CivilDateTime>,
    ordered: bool,
    last: Option<Timestamp>,
    done: bool,
    budget: Option<&'a super::WorkBudget>,
}

struct RuleStreams<'a, Z: TimeZoneResolver + ?Sized, const R: usize> {
    cursors: [Option<Cursor<'a, Z, &'a Rule>>; R],
    pending: [Option<Occurrence>; R],
}

impl<Z: TimeZoneResolver + ?Sized, const R: usize> RuleStreams<'_, Z, R> {
    const fn new() -> Self {
        Self {
            cursors: [const { None }; R],
            pending: [None; R],
        }
    }
}

impl<Z: TimeZoneResolver + ?Sized, const R: usize, const D: usize> fmt::Debug
    for SetCursor<'_, Z, R, D>
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetCursor")
            .field("last", &self.last)
            .field("done", &self.done)
            .finish_non_exhaustive()
    }
}

impl<Z: TimeZoneResolver + ?Sized, const R: usize, const D: usize> Iterator
    for SetCursor<'_, Z, R, D>
{
    type Item = Result<Occurrence, Error>;
    #[expect(
        clippy::inline_always,
        reason = "Check for exhaustion before entering the set merge."
    )]
    #[inline(always)]
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.next_included() {
            Ok(Some(occurrence)) => Some(Ok(occurrence)),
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

impl<Z: TimeZoneResolver + ?Sized, const R: usize, const D: usize> iter::FusedIterator
    for SetCursor<'_, Z, R, D>
{
}

impl<'a, Z: TimeZoneResolver + ?Sized, const R: usize, const D: usize> SetCursor<'a, Z, R, D> {
    /// Share one work budget across rule streams and explicit-date processing.
    #[must_use]
    pub fn with_work_budget(mut self, budget: &'a super::WorkBudget) -> Self {
        self.budget = Some(budget);
        self.expand_strides();
        for cursor in self.rule_cursors() {
            cursor.set_work_budget(budget);
        }
        self
    }

    fn rule_cursors(&mut self) -> impl Iterator<Item = &mut Cursor<'a, Z, &'a Rule>> {
        self.streams
            .iter_mut()
            .flat_map(|s| s.cursors.iter_mut().flatten())
    }

    // Budgets charge each rule separately. A budget can be attached even
    // after iteration starts, so restore the rank at the current watermark.
    fn expand_strides(&mut self) {
        if self.repeats.take().is_none() {
            return;
        }
        let streams = self.streams.insert(RuleStreams::new());
        let start = Start::new(self.set.start.local, TimeDomain::Utc);
        for (slot, rule) in streams
            .cursors
            .iter_mut()
            .zip(self.set.rules.iter().map_while(Option::as_ref))
        {
            let mut cursor = Cursor::from_validated(&rule, start, self.zone, (0, 0));
            if let Some(last) = self.last {
                cursor.seek(last);
            }
            *slot = Some(cursor);
        }
    }

    pub(super) fn set_upper_bound(&mut self, upper: Bound<Timestamp>) {
        self.expand_strides();
        for cursor in self.rule_cursors() {
            cursor.set_upper_bound(upper);
        }
    }

    pub(super) fn seek(&mut self, after: Timestamp) {
        for cursor in self.rule_cursors() {
            cursor.seek(after);
        }
    }

    fn next_included(&mut self) -> Result<Option<Occurrence>, Error> {
        if self.ordered && self.budget.is_none() && self.streams.is_none() {
            let value = merge_dates(
                &mut self.next_date,
                |local| {
                    let (stride, remaining) = self.repeats.as_mut()?;
                    // #[gamma::skip(assign.sub_to_add, literal.int_decrement, stmt.delete_assign, tag = "outofmem", reason = "A nondecreasing repeat count exhausted memory collecting an unbounded stream.")]
                    *remaining -= 1;
                    if *remaining == 0 {
                        return None;
                    }
                    local.checked_add_seconds(*stride)
                },
                self.set.start.domain != TimeDomain::Utc,
                &mut self.rdates,
                &mut self.exdates,
            );
            if let Some(value) = value {
                self.last = Some(value.instant);
            }
            return Ok(value);
        }
        let next_rule = |last| {
            let Some(streams) = &mut self.streams else {
                return Ok(None);
            };
            let mut best: Option<Occurrence> = None;
            for (cursor, pending) in streams.cursors.iter_mut().zip(&mut streams.pending) {
                // #[gamma::skip(loop.break_to_continue, tag = "equivalent", reason = "The occupied rule slots are a contiguous prefix; all remaining slots are empty.")]
                let Some(cursor) = cursor else { break };
                if pending.is_none_or(|value| Some(value.instant) == last) {
                    *pending = cursor.next().transpose()?;
                }
                if let Some(value) = *pending
                    && best.is_none_or(|old| value.instant < old.instant)
                {
                    best = Some(value);
                }
            }
            Ok(best)
        };
        if self.ordered && self.budget.is_none() {
            return merge_utc(
                next_rule,
                &mut self.last,
                self.set.start,
                Timestamp(self.set.start.local.unix_seconds()),
                self.set.start.domain != TimeDomain::Utc,
                &mut self.rdates,
                &mut self.exdates,
            );
        }
        merge_next(
            next_rule,
            &mut self.last,
            self.zone,
            &iter::once(self.set.start)
                .chain(self.set.rdates.iter().map_while(Option::as_ref).copied()),
            &self.set.exdates.iter().map_while(Option::as_ref).copied(),
            self.budget,
        )
    }
}

pub(super) fn explicit<Z: TimeZoneResolver + ?Sized>(
    value: Start,
    zone: &Z,
) -> Result<Occurrence, Error> {
    let local = value.local;
    if value.domain == TimeDomain::Utc {
        return Ok(Occurrence {
            local,
            instant: Timestamp(local.unix_seconds()),
        });
    }
    let resolved = crate::core::resolve(
        zone,
        local,
        Policies {
            gap: GapPolicy::ShiftForward,
            ..Policies::default()
        },
    )?;
    let instant =
        resolved[0].expect("validated Earlier/ShiftForward resolution has a first occurrence");
    let b = bounds(value, zone)?;
    let offset = local
        .unix_seconds()
        .checked_sub(instant.0)
        .ok_or(Error::TimeZone(ResolveError::InvalidResolution))?;
    if offset < i64::from(b.0) || offset > i64::from(b.1) {
        return Err(Error::TimeZone(ResolveError::InvalidResolution));
    }
    Ok(Occurrence { local, instant })
}

pub(super) fn merge_next<
    Z: TimeZoneResolver + ?Sized,
    I: Iterator<Item = Start> + Clone,
    E: Iterator<Item = Start> + Clone,
>(
    next_rule: impl FnMut(Option<Timestamp>) -> Result<Option<Occurrence>, Error>,
    last: &mut Option<Timestamp>,
    zone: &Z,
    inclusions: &I,
    exclusions: &E,
    budget: Option<&super::WorkBudget>,
) -> Result<Option<Occurrence>, Error> {
    merge_streams(
        next_rule,
        last,
        |mut best, last| {
            for local in (*inclusions).clone() {
                if let Some(budget) = budget {
                    budget.charge()?;
                }
                let value = explicit(local, zone)?;
                if last.is_some_and(|last| value.instant <= last) {
                    continue;
                }
                if best.is_none_or(|old| value.instant < old.instant) {
                    best = Some(value);
                }
            }
            Ok(best)
        },
        |value| {
            for local in (*exclusions).clone() {
                if let Some(budget) = budget {
                    budget.charge()?;
                }
                if explicit(local, zone)?.instant == value.instant {
                    return Ok(true);
                }
            }
            Ok(false)
        },
    )
}

// With at most one progression the merge needs no instant watermark. Compare local
// keys and convert only the surviving (non-excluded) dates to Unix seconds.
pub(super) fn merge_dates(
    next: &mut Option<CivilDateTime>,
    mut advance: impl FnMut(CivilDateTime) -> Option<CivilDateTime>,
    mixed_domains: bool,
    rdates: &mut impl OrderedDates,
    exdates: &mut impl OrderedDates,
) -> Option<Occurrence> {
    loop {
        let local = if let Some(local) = *next
            && rdates.peek().is_none_or(|date| local < date.local)
        {
            *next = advance(local);
            local
        } else {
            let local = rdates.next()?.local;
            if *next == Some(local) {
                *next = advance(local);
            }
            // #[gamma::skip(cond.always_true, tag = "equivalent", reason = "For a single domain the stored dates are already unique.")]
            if mixed_domains {
                // #[gamma::skip(cond.negate, option.is_some_to_is_none, tag = "timeout", reason = "The merge stalled when next_if stopped consuming dates.")]
                while rdates.next_if(|date| date.local == local).is_some() {}
            }
            local
        };
        // #[gamma::skip(cond.negate, option.is_some_to_is_none, tag = "timeout", reason = "The merge stalled when next_if stopped consuming dates.")]
        while exdates.next_if(|date| date.local < local).is_some() {}
        if exdates.peek().is_none_or(|date| date.local != local) {
            return Some(Occurrence {
                local,
                instant: Timestamp(local.unix_seconds()),
            });
        }
    }
}

pub(super) fn merge_utc(
    next_rule: impl FnMut(Option<Timestamp>) -> Result<Option<Occurrence>, Error>,
    last: &mut Option<Timestamp>,
    start: Start,
    origin: Timestamp,
    mixed_domains: bool,
    rdates: &mut impl OrderedDates,
    exdates: &mut impl OrderedDates,
) -> Result<Option<Occurrence>, Error> {
    merge_streams(
        next_rule,
        last,
        |mut best, last| {
            // #[gamma::skip(logical.and_remove_right, relational.lt_to_le, tag = "equivalent", reason = "In UTC order a rule cannot precede DTSTART and an equal instant has identical local metadata.")]
            if Some(origin) > last && best.is_none_or(|old| origin < old.instant) {
                best = Some(Occurrence {
                    local: start.local,
                    instant: origin,
                });
            }
            if let Some(date) =
                rdates.next_if(|date| best.is_none_or(|old| date.local <= old.local))
            {
                // #[gamma::skip(cond.always_true, tag = "equivalent", reason = "For a single domain the stored dates are already unique.")]
                if mixed_domains {
                    // Different domains can denote the same zero-offset instant.
                    // #[gamma::skip(cond.negate, option.is_some_to_is_none, tag = "timeout", reason = "The merge stalled when next_if stopped consuming dates.")]
                    while rdates.next_if(|next| next.local == date.local).is_some() {}
                }
                best = Some(Occurrence {
                    local: date.local,
                    instant: Timestamp(date.local.unix_seconds()),
                });
            }
            Ok(best)
        },
        |value| {
            // #[gamma::skip(cond.negate, option.is_some_to_is_none, tag = "timeout", reason = "Inverting the EXDATE drain spins when no exclusion can be consumed.")]
            while exdates.next_if(|d| d.local < value.local).is_some() {}
            Ok(exdates.peek().is_some_and(|d| d.local == value.local))
        },
    )
}

fn merge_streams(
    mut next_rule: impl FnMut(Option<Timestamp>) -> Result<Option<Occurrence>, Error>,
    last: &mut Option<Timestamp>,
    mut include: impl FnMut(Option<Occurrence>, Option<Timestamp>) -> Result<Option<Occurrence>, Error>,
    mut exclude: impl FnMut(Occurrence) -> Result<bool, Error>,
) -> Result<Option<Occurrence>, Error> {
    loop {
        let best = next_rule(*last)?;
        let Some(value) = include(best, *last)? else {
            return Ok(None);
        };
        // #[gamma::skip(stmt.delete_assign, tag = "outofmem", reason = "Without a watermark the merge emits duplicates indefinitely; rrule_dst exhausted its 129 MB limit.")]
        *last = Some(value.instant);
        if !exclude(value)? {
            return Ok(Some(value));
        }
    }
}

fn split_once_quoted(raw: &str, separator: char) -> Result<(&str, &str), Error> {
    let (left, right) = raw.split_once(separator).ok_or(Error::InvalidRule)?;
    // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "Without a quote before the separator the quoted scan splits at the same position.")]
    if !left.contains('"') {
        return Ok((left, right));
    }
    let mut quoted = false;
    for (index, c) in raw.char_indices() {
        if c == '"' {
            quoted = !quoted;
        }

        if c == separator && !quoted {
            return Ok((&raw[..index], &raw[index + 1..]));
        }
    }
    Err(Error::InvalidRule)
}

#[cfg(feature = "periods")]
pub(super) fn period_line<'a>(
    raw: &'a str,
    tzid: Option<&str>,
) -> Result<Option<(&'a str, TimeDomain)>, Error> {
    // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "PeriodSet already validated these identical lines with the same label in parse_properties.")]
    let line = content_line_kind(raw, tzid, true)?;
    if line.kind != ContentValue::Period {
        return Ok(None);
    }
    Ok(Some((
        line.value,
        if line.zoned {
            TimeDomain::Zoned
        } else {
            TimeDomain::Floating
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::{Error, RecurrenceSet, Rule, Start, TimeDomain, content_line, insert};
    use crate::core::{CivilDateTime, Utc};
    use std::format;

    #[test]
    fn simple_headers_cannot_bypass_parameter_or_label_validation() {
        for (parameter, label) in [
            ("Zone", "Zone"),
            ("xyzzyZone", "Zone"),
            ("TZID=A;X=Y", "A;X=Y"),
            ("TZID=A\tB", "A\tB"),
        ] {
            let raw = format!("DTSTART;{parameter}:20240101T000000");
            assert!(content_line(&raw, Some(label)).is_err(), "{raw}");
        }
        let long = format!(
            "DTSTART:20240101T000000Z\r\nRDATE:{}20240102T000000Z",
            "20240102T000000Z,".repeat(1024)
        );
        RecurrenceSet::<0, 1>::parse(long, None).expect("unfolded input needs no fold buffer");
    }

    #[test]
    fn common_counted_strides_stay_compact_until_a_bound_or_budget_needs_each_rule() {
        use crate::{core::Timestamp, rrule::WorkBudget};
        use ::core::ops::Bound;
        let set = RecurrenceSet::<3, 0>::parse(
            "DTSTART:19700101T000000Z\nRRULE:FREQ=SECONDLY;COUNT=2\nRRULE:FREQ=SECONDLY;COUNT=4",
            None,
        )
        .expect("set");
        let mut cursor = set.cursor(&Utc).expect("cursor");
        assert_eq!(cursor.repeats, Some((1, 4)));
        assert!(cursor.streams.is_none());
        cursor.set_upper_bound(Bound::Excluded(Timestamp(1)));
        assert_eq!(
            cursor.next().expect("origin").expect("UTC").instant,
            Timestamp(0)
        );
        assert_eq!(cursor.next(), None);
        let budget = WorkBudget::new(9);
        let mut cursor = set.cursor(&Utc).expect("cursor").with_work_budget(&budget);
        assert_eq!(
            cursor.next().expect("origin").expect("UTC").instant,
            Timestamp(0)
        );
        assert_eq!(budget.remaining(), 0);
        let uncounted = RecurrenceSet::<2, 0>::parse(
            "DTSTART:19700101T000000Z\nRRULE:FREQ=DAILY;COUNT=2\nRRULE:FREQ=DAILY",
            None,
        )
        .expect("set");
        assert!(uncounted.cursor(&Utc).expect("cursor").streams.is_some());
    }

    #[test]
    fn conservative_offset_bounds_do_not_enable_fixed_stride_arithmetic() {
        use crate::core::{LocalResolution, ResolveError, TimeZoneResolver, Timestamp};
        struct WideUtc;
        impl TimeZoneResolver for WideUtc {
            fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
                Utc.local_at(instant)
            }
            fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
                Utc.resolve(local)
            }
            fn offset_bounds(&self) -> (i32, i32) {
                (-1, 1)
            }
            fn guarantees_utc(&self) -> bool {
                true
            }
        }
        let set =
            RecurrenceSet::<1, 0>::parse("DTSTART:19700101T000000\nRRULE:FREQ=DAILY;COUNT=2", None)
                .expect("set");
        let cursor = set.cursor(&WideUtc).expect("cursor");
        assert!(cursor.ordered);
        assert!(cursor.streams.is_some());
        assert_eq!(cursor.repeats, None);
        let mut count = 0;
        for item in cursor {
            let occurrence = item.expect("resolved");
            assert_eq!(WideUtc.local_at(occurrence.instant), Ok(occurrence.local));
            count += 1;
        }
        assert_eq!(count, 2);
    }

    #[test]
    fn ordered_merge_consumes_equal_domains_but_not_the_following_inclusion() {
        use crate::core::FixedOffset;
        let text = "DTSTART:20240101T000000\nRRULE:FREQ=MONTHLY;COUNT=1\nRDATE:20240102T000000,20240103T000000\nRDATE:20240102T000000Z";
        let set = RecurrenceSet::<1, 3>::parse(text, None).expect("set");
        let mut cursor = set.cursor(&Utc).expect("cursor");
        assert!(cursor.ordered);
        for day in 1..=3 {
            assert_eq!(cursor.next().expect("day").expect("UTC").local.day(), day);
        }
        assert_eq!(cursor.rdates.next(), None);
        assert_eq!(cursor.next(), None);
        let offset = FixedOffset::new(3600).expect("offset");
        let mixed = RecurrenceSet::<0, 2>::parse(
            "DTSTART:20240101T000000Z\nRDATE:20240102T000000Z\nEXDATE:20240102T010000",
            None,
        )
        .expect("mixed");
        assert_eq!(mixed.cursor(&offset).expect("cursor").count(), 1);
        let utc = RecurrenceSet::<0, 0>::parse("DTSTART:20240101T000000Z", None).expect("UTC");
        assert!(utc.cursor(&offset).expect("cursor").ordered);
        #[cfg(feature = "alloc")]
        {
            use crate::rrule::{AllocRecurrenceSet, SetLimits};
            let dynamic = AllocRecurrenceSet::parse(text, None, SetLimits { rules: 1, dates: 3 })
                .expect("set");
            let mut cursor = dynamic.cursor(&Utc).expect("cursor");
            for day in 1..=3 {
                assert_eq!(cursor.next().expect("day").expect("UTC").local.day(), day);
            }
            assert_eq!(cursor.next(), None);
        }
    }

    #[test]
    fn parameter_tokens_validate_names_values_and_balanced_extension_lists() {
        for raw in [
            "DÉSTART:20240101T000000Z",
            "DTSTART;VALUE=DÁTÉ:20240101T000000Z",
        ] {
            assert_eq!(content_line(raw, None).err(), Some(Error::InvalidRule));
        }
        for value in ["token", "\"quoted\"", "\"one\",two", "\"地域\""] {
            assert_eq!(super::validate_other_parameter("X-TEXT", value), Ok(()));
        }
        assert_eq!(
            super::validate_other_parameter("X-TEXT", "\"unterminated"),
            Err(Error::InvalidRule)
        );
        for (key, value) in [
            ("", "token"),
            ("X_BAD", "token"),
            ("X-TEXT", "a\"b"),
            ("X-TEXT", "\"a\"b"),
            ("X-TEXT", "a:b"),
            ("X-TEXT", "a;b"),
            ("X-TEXT", "a\0b"),
        ] {
            assert_eq!(
                super::validate_other_parameter(key, value),
                Err(Error::InvalidRule)
            );
        }
    }

    #[test]
    fn content_headers_validate_whitespace_parameters_and_value_domains() {
        for (raw, expected) in [
            ("", Err(Error::Unsupported)),
            (" DTSTART:20240101T000000Z", Err(Error::Unsupported)),
            ("\tDTSTART:20240101T000000Z", Err(Error::Unsupported)),
            ("DTSTART\r:20240101T000000Z", Err(Error::Unsupported)),
            ("DTSTART:", Err(Error::InvalidRule)),
            ("DTSTART;VALUE:20240101T000000Z", Err(Error::InvalidRule)),
            (
                "DTSTART;VALUE=JUNK:20240101T000000Z",
                Err(Error::Unsupported),
            ),
            ("DTSTART;UNKNOWN=Zone:20240101T000000", Ok(())),
            (
                "DTSTART;VALUE=\u{e9}:20240101T000000Z",
                Err(Error::InvalidRule),
            ),
            (
                "DTSTART;VALUE=\"DATE\"\"\":20240101",
                Err(Error::InvalidRule),
            ),
            ("DTSTART;VALUE=DATE-TIME:20240101T000000Z", Ok(())),
            ("DTSTART;VALUE=DATE:20240101", Ok(())),
            ("xDTSTART:20240101T000000Z", Ok(())),
        ] {
            assert_eq!(
                content_line(raw, Some("Zone")).map(|_| ()),
                expected,
                "{raw:?}"
            );
        }
        assert!(matches!(
            content_line("DTSTART;TZID=\"\":20240101T000000", Some("")),
            Err(Error::DomainMismatch)
        ));
        assert_eq!(
            super::validate_other_parameter("X-TEXT", "\"unterminated"),
            Err(Error::InvalidRule)
        );
        for (raw, expected) in [
            ("DTSTART;VALUE=DATE:20240101T000000Z", Error::DomainMismatch),
            ("DTSTART:20240101", Error::DomainMismatch),
            (
                "DTSTART;VALUE=DATE;TZID=Zone:20240101",
                Error::DomainMismatch,
            ),
            (
                "DTSTART:20240101T000000/20240102T000000",
                Error::Unsupported,
            ),
            ("DTSTART:20240101T00000x", Error::InvalidRule),
            ("DTSTART:20240101T00000\0", Error::InvalidRule),
        ] {
            let line = content_line(raw, Some("Zone")).expect("header");
            assert_eq!(line.date(line.value), Err(expected), "{raw:?}");
        }
        assert!(matches!(
            RecurrenceSet::<0, 0>::parse("DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY", None)
                .map_err(Error::without_location),
            Err(Error::Capacity)
        ));
        assert!(matches!(
            RecurrenceSet::<0, 0>::parse("DTSTART:20240101T000000Z\nRRULE:FREQ=UNKNOWN", None)
                .map_err(Error::without_location),
            Err(Error::InvalidRule)
        ));
        assert!(matches!(
            RecurrenceSet::<0, 0>::parse("\u{e9}:value\nDTSTART:20240101T000000Z", None)
                .map_err(Error::without_location),
            Err(Error::InvalidRule)
        ));
    }

    #[test]
    fn insertion_orders_explicit_dates_and_set_construction_preserves_errors() {
        let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date");
        let mut dates = [None; 4];
        for day in [3, 1, 4, 2] {
            insert(
                &mut dates,
                Start::new(
                    CivilDateTime::new(2024, 1, day, 0, 0, 0).expect("date"),
                    TimeDomain::Utc,
                ),
            )
            .expect("capacity");
        }
        assert_eq!(
            dates.map(|date| date.expect("filled").local.day()),
            [1, 2, 3, 4]
        );
        let mut set =
            RecurrenceSet::<1, 0>::new(Start::new(local, TimeDomain::Floating)).expect("set");
        set.add_rule(Rule::parse("FREQ=DAILY;UNTIL=20240102T000000Z").expect("rule"))
            .expect("capacity");
        assert!(matches!(set.cursor(&Utc), Err(Error::DomainMismatch)));
        assert!(matches!(set.add_exdate(local), Err(Error::Capacity)));
        let invalid_date = Start::new(
            local.checked_add_seconds(1).expect("date"),
            TimeDomain::Date,
        );
        assert!(matches!(
            set.add_rdate_value(invalid_date),
            Err(Error::DomainMismatch)
        ));
    }

    #[test]
    fn equal_local_dates_preserve_domain_insertion_order() {
        let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date");
        for domains in [
            [TimeDomain::Utc, TimeDomain::Floating, TimeDomain::Zoned],
            [TimeDomain::Zoned, TimeDomain::Floating, TimeDomain::Utc],
        ] {
            let mut dates = [None; 3];
            for domain in domains {
                insert(&mut dates, Start::new(local, domain)).expect("capacity");
            }
            assert_eq!(dates.map(|date| date.expect("filled").domain), domains);
        }
    }

    #[test]
    fn extension_parameter_lists_keep_quote_state_and_reject_each_control_character() {
        for value in [
            "",
            "plain",
            "\"\"",
            "\"a;b:c\"",
            "\"a,b\",plain",
            "\"a\",\"b\"",
            "\t",
            "\"\t\"",
        ] {
            assert_eq!(
                super::validate_other_parameter("X-TEXT", value),
                Ok(()),
                "{value:?}"
            );
        }
        for value in ["a\"b", "\"a\"\"b\"", "\"a\"b", "a;b", "a:b", "\"a\",b\"c"] {
            assert_eq!(
                super::validate_other_parameter("X-TEXT", value),
                Err(Error::InvalidRule),
                "{value:?}"
            );
        }
        for byte in (0..=31).chain([127]) {
            if byte == b'\t' {
                continue;
            }
            let value = format!("a{}b", char::from(byte));
            assert_eq!(
                super::validate_other_parameter("X-TEXT", &value),
                Err(Error::InvalidRule)
            );
        }
        for raw in [
            "DTSTART;X-TEXT=plain;VALUE=DATE;X-OTHER=\"a,b\":20240101",
            "DTSTART;X-TEXT=\"a,b\";TZID=X;X-OTHER=plain:20240101T000000",
        ] {
            assert!(content_line(raw, Some("X")).is_ok(), "{raw}");
        }
        assert!(matches!(
            content_line("DTSTART;VALUE=PERIOD:20240101T000000", None),
            Err(Error::Unsupported)
        ));
    }
}

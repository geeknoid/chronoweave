use super::{Error, Start, TimeDomain};
use crate::core::{CivilDate, CivilDateTime, DateError, ParseField, Timestamp, input_offset};
use ::core::{iter, str::FromStr};

const SHORT_BOUND: i32 = 53;

// Short, validated ASCII tokens need no UTF-8 pattern searcher.
fn parts(input: &str, delimiter: u8) -> impl Iterator<Item = &str> {
    let mut rest = Some(input);
    iter::from_fn(move || {
        let input = rest.take()?;
        Some(
            if let Some(index) = input.bytes().position(|b| b == delimiter) {
                rest = Some(&input[index + 1..]);
                &input[..index]
            } else {
                input
            },
        )
    })
}

fn property(part: &str) -> Option<(&str, &str)> {
    let index = part.bytes().position(|b| b == b'=')?;
    Some((&part[..index], &part[index + 1..]))
}

fn non_ascii_error(input: &str) -> Error {
    Error::InvalidRule.at(
        ParseField::Property,
        input.bytes().position(|byte| !byte.is_ascii()).unwrap_or(
            // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "The preceding non-ASCII guard guarantees that position finds a byte.")]
            0,
        ),
    )
}

/// The unit of a recurrence interval, ordered from fine to coarse.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Frequency {
    /// Each second.
    Secondly,
    /// Each minute.
    Minutely,
    /// Each hour.
    Hourly,
    /// Each day.
    Daily,
    /// Each week, aligned to WKST.
    Weekly,
    /// Each calendar month.
    Monthly,
    /// Each calendar year.
    Yearly,
}

/// An inclusive recurrence boundary with an explicit value domain.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Until {
    /// A floating clock reading.
    Local(CivilDateTime),
    /// An absolute UTC instant.
    Utc(Timestamp),
    /// An all-day date.
    Date(CivilDate),
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct SignedMask<const WORDS: usize = 6> {
    positive: [u64; WORDS],
    negative: [u64; WORDS],
}

impl<const WORDS: usize> Default for SignedMask<WORDS> {
    fn default() -> Self {
        Self {
            positive: [0; WORDS],
            negative: [0; WORDS],
        }
    }
}

impl<const WORDS: usize> SignedMask<WORDS> {
    fn parse(value: &str, bound: i32) -> Result<Self, Error> {
        let mut mask = Self::default();
        for item in parts(value, b',') {
            signed_width(item, if bound <= SHORT_BOUND { 2 } else { 3 })?;
            // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "signed_width validates a sign and at most three ASCII digits, which number always parses into i32.")]
            let n = number(item)?;
            if n == 0 || !(-bound..=bound).contains(&n) {
                return Err(Error::InvalidRule);
            }
            mask.insert(n);
        }
        Ok(mask)
    }

    pub(super) fn insert(&mut self, value: i32) {
        let n = value.unsigned_abs() as usize;
        let mask = if value.is_positive() {
            &mut self.positive
        } else {
            &mut self.negative
        };
        mask[n / 64] |= 1 << (n % 64);
    }

    pub(super) fn has(&self, value: i32) -> bool {
        let n = value.unsigned_abs() as usize;
        let mask = if value.is_positive() {
            &self.positive
        } else {
            &self.negative
        };
        mask.get(n / 64)
            .is_some_and(|word| word & (1 << (n % 64)) != 0)
    }

    pub(super) fn matches(&self, position: i32, size: i32) -> bool {
        self.has(position) || self.has(position - size - 1)
    }

    // For sets shorter than a word, align both signed masks to rank zero.
    pub(super) fn ranks(&self, total: u32) -> u64 {
        let backwards = self.negative[0].reverse_bits() >> (63 - total);
        ((self.positive[0] >> 1) | backwards) & ((1_u64 << total) - 1)
    }
}

impl SignedMask {
    pub(super) fn short(&self) -> SignedMask<1> {
        SignedMask {
            positive: [self.positive[0]],
            negative: [self.negative[0]],
        }
    }

    pub(super) fn next_rank(&self, from: u32, total: u32) -> Option<u32> {
        // #[gamma::skip(relational.ge_to_gt, tag = "equivalent", reason = "The signed multiword scan selects the same ranks, including no rank at the exclusive end.")]
        if from >= total {
            return None;
        }
        // #[gamma::skip(cond.always_false, literal.int_decrement, literal.int_to_one, literal.int_to_zero, tag = "equivalent", reason = "The signed multiword scan selects the same ranks, including no rank at the exclusive end.")]
        if total < 64 {
            let available = self.ranks(total) & (u64::MAX << from);
            return (available != 0).then(|| available.trailing_zeros());
        }
        let mut next = total;
        for (word, (&positive, &negative)) in self.positive.iter().zip(&self.negative).enumerate() {
            let base = u32::try_from(word).unwrap_or_default() * 64;
            // #[gamma::skip(collection.reverse_array, tag = "equivalent", reason = "Both signed masks contribute to the same minimum rank, independently of traversal order.")]
            for (mut mask, backwards) in [(positive, false), (negative, true)] {
                while mask != 0 {
                    let position = base + mask.trailing_zeros();
                    // #[gamma::skip(arith.sub_to_add, arith.sub_to_div, assign.and_to_or, literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "Recorded timeout when rank enumeration fails to clear the selected bit.")]
                    mask &= mask - 1;
                    // Zero exists only in the negative mask and maps to the excluded total rank.
                    if position > total {
                        // #[gamma::skip(loop.break_to_continue, tag = "equivalent", reason = "Selected positions increase within each fixed mask word; every remaining position also exceeds total and is discarded.")]
                        break;
                    }
                    let rank = if backwards {
                        total - position
                    } else {
                        position - 1
                    };
                    if rank >= from {
                        next = next.min(rank);
                    }
                }
            }
        }
        (next < total).then_some(next)
    }
}

/// A validated recurrence rule that you can reuse for independent queries.
///
/// `Display` formats a canonical RRULE value without the `RRULE:` prefix.
/// Parse that output with [`Self::parse`] to restore the rule.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Rule {
    pub(super) frequency: Frequency,
    pub(super) interval: u32,
    pub(super) count: Option<u32>,
    pub(super) until: Option<Until>,
    pub(super) present: u16,
    pub(super) second: u64,
    pub(super) minute: u64,
    pub(super) hour: u64,
    pub(super) month: u64,
    pub(super) day: [SignedMask<1>; 7],
    pub(super) weekdays: u8,
    pub(super) ordinal: bool,
    pub(super) monthday: SignedMask<1>,
    pub(super) yearday: SignedMask,
    pub(super) weekno: SignedMask<1>,
    pub(super) setpos: SignedMask,
    pub(super) wkst: i64,
}

pub(super) const SECOND: u16 = 1 << 4;
pub(super) const FREQ: u16 = 1;
pub(super) const INTERVAL: u16 = 1 << 1;
pub(super) const COUNT: u16 = 1 << 2;
pub(super) const UNTIL: u16 = 1 << 3;
pub(super) const WKST: u16 = 1 << 13;
pub(super) const MINUTE: u16 = 1 << 5;
pub(super) const HOUR: u16 = 1 << 6;
pub(super) const DAY: u16 = 1 << 7;
pub(super) const MONTHDAY: u16 = 1 << 8;
pub(super) const YEARDAY: u16 = 1 << 9;
pub(super) const WEEKNO: u16 = 1 << 10;
pub(super) const MONTH: u16 = 1 << 11;
pub(super) const SETPOS: u16 = 1 << 12;

impl Rule {
    /// Recurrence frequency.
    #[must_use]
    pub const fn frequency(&self) -> Frequency {
        self.frequency
    }

    /// Positive interval between periods.
    #[must_use]
    pub const fn interval(&self) -> u32 {
        self.interval
    }

    /// Maximum number of valid rule occurrences.
    #[must_use]
    pub const fn count(&self) -> Option<u32> {
        self.count
    }

    /// Inclusive boundary and its explicit value domain.
    #[must_use]
    pub const fn until(&self) -> Option<Until> {
        self.until
    }

    /// Parse an RFC 5545 RRULE value without allocations.
    ///
    /// Pass a value such as `FREQ=DAILY;COUNT=3`, without the `RRULE:` prefix.
    /// Field names and weekday names are case-insensitive.
    ///
    /// # Errors
    /// Rejects duplicate or unknown fields, invalid ranges, and combinations that RFC 5545 prohibits.
    pub fn parse(input: impl AsRef<str>) -> Result<Self, Error> {
        Self::parse_str(input.as_ref())
    }

    fn parse_str(input: &str) -> Result<Self, Error> {
        if !input.is_ascii() {
            return Err(non_ascii_error(input));
        }
        let mut rule = Self::empty();
        for part in parts(input, b';') {
            let parsed = (|| -> Result<(), Error> {
                let (name, value) = property(part).ok_or(Error::InvalidRule)?;
                let bit = match_name(name).ok_or(Error::Unsupported)?;
                if rule.present & bit != 0 {
                    return Err(Error::InvalidRule);
                }
                rule.present |= bit;
                match bit {
                    FREQ => rule.frequency = frequency(value)?,
                    INTERVAL => rule.interval = positive(value)?,
                    COUNT => rule.count = Some(positive(value)?),
                    UNTIL => rule.until = Some(parse_until(value)?),
                    SECOND | MINUTE | HOUR | MONTH => {
                        let (low, high) = unsigned_bounds(bit);
                        let mut mask = 0;
                        let mut bytes = value.as_bytes();
                        loop {
                            let n = match bytes {
                                [a @ b'0'..=b'9', b @ b'0'..=b'9', rest @ ..] => {
                                    bytes = rest;
                                    i32::from(decimal_pair([*a, *b]))
                                }
                                [a @ b'0'..=b'9', rest @ ..] => {
                                    bytes = rest;
                                    i32::from(a - b'0')
                                }
                                _ => return Err(Error::InvalidRule),
                            };
                            let n = if bit == SECOND && n == 60 { 59 } else { n };
                            if !(low..=high).contains(&n) {
                                return Err(Error::InvalidRule);
                            }
                            mask |= 1_u64 << n;
                            match bytes {
                                [] => break,
                                [b',', rest @ ..] => bytes = rest,
                                _ => return Err(Error::InvalidRule),
                            }
                        }
                        match bit {
                            SECOND => rule.second = mask,
                            MINUTE => rule.minute = mask,
                            HOUR => rule.hour = mask,
                            _ => rule.month = mask,
                        }
                    }
                    DAY => {
                        for item in parts(value, b',') {
                            if item.len() < 2 {
                                return Err(Error::InvalidRule);
                            }
                            let (prefix, suffix) = item.split_at(item.len() - 2);
                            let weekday = weekday(suffix)?;
                            if prefix.is_empty() {
                                rule.weekdays |= 1 << weekday;
                            } else {
                                signed_width(prefix, 2)?;
                                // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "signed_width validates a sign and at most two ASCII digits, which number always parses into i32.")]
                                let n = number(prefix)?;
                                if n == 0 || !(-53..=53).contains(&n) {
                                    return Err(Error::InvalidRule);
                                }
                                rule.ordinal = true;
                                rule.day[usize::from(weekday)].insert(n);
                            }
                        }
                    }
                    MONTHDAY => rule.monthday = SignedMask::parse(value, 31)?,
                    YEARDAY => rule.yearday = SignedMask::parse(value, 366)?,
                    WEEKNO => rule.weekno = SignedMask::parse(value, 53)?,
                    SETPOS => rule.setpos = SignedMask::parse(value, 366)?,
                    _ => rule.wkst = i64::from(weekday(value)?),
                }
                Ok(())
            })();
            parsed.map_err(|error| {
                let flag = property(part).and_then(|(name, _)| match_name(name));
                error.at(
                    property_field(flag),
                    input_offset(input, part) + part.find('=').map_or(0, |index| index + 1),
                )
            })?;
        }
        rule.validate(rule.ordinal).map_err(|error| {
            error.at(
                if rule.has(FREQ) {
                    ParseField::Property
                } else {
                    ParseField::Frequency
                },
                0,
            )
        })?;
        Ok(rule)
    }

    fn empty() -> Self {
        Self {
            frequency: Frequency::Daily,
            interval: 1,
            count: None,
            until: None,
            present: 0,
            second: 0,
            minute: 0,
            hour: 0,
            month: 0,
            day: [SignedMask::default(); 7],
            weekdays: 0,
            ordinal: false,
            monthday: SignedMask::default(),
            yearday: SignedMask::default(),
            weekno: SignedMask::default(),
            setpos: SignedMask::default(),
            wkst: 0,
        }
    }

    pub(super) fn validate(&self, ordinal: bool) -> Result<(), Error> {
        if self.present & FREQ == 0 {
            return Err(Error::InvalidRule);
        }
        if self.count.is_some() && self.until.is_some()
            || self.present & WEEKNO != 0 && self.frequency != Frequency::Yearly
            || self.present & YEARDAY != 0
                && matches!(
                    self.frequency,
                    Frequency::Daily | Frequency::Weekly | Frequency::Monthly
                )
            || self.present & MONTHDAY != 0 && self.frequency == Frequency::Weekly
            || ordinal && !matches!(self.frequency, Frequency::Monthly | Frequency::Yearly)
            || ordinal && self.present & WEEKNO != 0
            || self.present & SETPOS != 0
                && self.present
                    & (SECOND | MINUTE | HOUR | DAY | MONTHDAY | YEARDAY | WEEKNO | MONTH)
                    == 0
        {
            return Err(Error::InvalidCombination);
        }
        Ok(())
    }

    pub(super) const fn has(&self, bit: u16) -> bool {
        self.present & bit != 0
    }
}

fn property_field(flag: Option<u16>) -> ParseField {
    match flag {
        Some(FREQ) => ParseField::Frequency,
        Some(INTERVAL) => ParseField::Interval,
        Some(COUNT) => ParseField::Count,
        Some(UNTIL) => ParseField::Until,
        Some(SECOND) => ParseField::BySecond,
        Some(MINUTE) => ParseField::ByMinute,
        Some(HOUR) => ParseField::ByHour,
        Some(DAY) => ParseField::ByDay,
        Some(MONTHDAY) => ParseField::ByMonthDay,
        Some(YEARDAY) => ParseField::ByYearDay,
        Some(WEEKNO) => ParseField::ByWeekNumber,
        Some(MONTH) => ParseField::ByMonth,
        Some(SETPOS) => ParseField::BySetPosition,
        Some(WKST) => ParseField::WeekStart,
        _ => ParseField::Property,
    }
}

fn unsigned_bounds(flag: u16) -> (i32, i32) {
    match flag {
        HOUR => (0, 23),
        MONTH => (1, 12),
        _ => (0, 59),
    }
}

fn match_name(name: &str) -> Option<u16> {
    Some(match name.len() {
        4 if name.eq_ignore_ascii_case("FREQ") => FREQ,
        4 if name.eq_ignore_ascii_case("WKST") => WKST,
        5 if name.eq_ignore_ascii_case("COUNT") => COUNT,
        5 if name.eq_ignore_ascii_case("UNTIL") => UNTIL,
        5 if name.eq_ignore_ascii_case("BYDAY") => DAY,
        6 if name.eq_ignore_ascii_case("BYHOUR") => HOUR,
        7 if name.eq_ignore_ascii_case("BYMONTH") => MONTH,
        8 if name.eq_ignore_ascii_case("INTERVAL") => INTERVAL,
        8 if name.eq_ignore_ascii_case("BYSECOND") => SECOND,
        8 if name.eq_ignore_ascii_case("BYMINUTE") => MINUTE,
        8 if name.eq_ignore_ascii_case("BYWEEKNO") => WEEKNO,
        8 if name.eq_ignore_ascii_case("BYSETPOS") => SETPOS,
        9 if name.eq_ignore_ascii_case("BYYEARDAY") => YEARDAY,
        10 if name.eq_ignore_ascii_case("BYMONTHDAY") => MONTHDAY,
        _ => return None,
    })
}

fn frequency(value: &str) -> Result<Frequency, Error> {
    Ok(match value.len() {
        5 if value.eq_ignore_ascii_case("DAILY") => Frequency::Daily,
        6 if value.eq_ignore_ascii_case("HOURLY") => Frequency::Hourly,
        6 if value.eq_ignore_ascii_case("WEEKLY") => Frequency::Weekly,
        6 if value.eq_ignore_ascii_case("YEARLY") => Frequency::Yearly,
        7 if value.eq_ignore_ascii_case("MONTHLY") => Frequency::Monthly,
        8 if value.eq_ignore_ascii_case("SECONDLY") => Frequency::Secondly,
        8 if value.eq_ignore_ascii_case("MINUTELY") => Frequency::Minutely,
        _ => return Err(Error::InvalidRule),
    })
}

fn unsigned_width(value: &str, width: usize) -> Result<(), Error> {
    if value.is_empty() || value.len() > width || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::InvalidRule);
    }
    Ok(())
}

fn signed_width(value: &str, width: usize) -> Result<(), Error> {
    unsigned_width(
        value
            .strip_prefix(
                // #[gamma::skip(collection.reverse_array, tag = "equivalent", reason = "Prefix alternatives form an unordered set of two distinct signs.")]
                ['+', '-'],
            )
            .unwrap_or(value),
        width,
    )
}

fn number(value: &str) -> Result<i32, Error> {
    let (negative, digits) = if let Some(rest) = value.strip_prefix('-') {
        (true, rest)
    } else {
        (false, value.strip_prefix('+').unwrap_or(value))
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::InvalidRule);
    }
    let mut n = 0_i32;
    for b in digits.bytes() {
        n = n
            .checked_mul(10)
            .and_then(|n| n.checked_add(i32::from(b - b'0')))
            .ok_or(Error::InvalidRule)?;
    }
    Ok(if negative { -n } else { n })
}

fn positive(value: &str) -> Result<u32, Error> {
    let mut n = 0_u32;
    for b in value.bytes() {
        if !b.is_ascii_digit() {
            return Err(Error::InvalidRule);
        }
        n = n
            .checked_mul(10)
            .and_then(|n| n.checked_add(u32::from(b - b'0')))
            .ok_or(Error::InvalidRule)?;
    }
    if n == 0 {
        Err(Error::InvalidRule)
    } else {
        Ok(n)
    }
}

fn weekday(value: &str) -> Result<u8, Error> {
    ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
        .iter()
        .position(|n| value.eq_ignore_ascii_case(n))
        .and_then(|n| u8::try_from(n).ok())
        .ok_or(Error::InvalidRule)
}

#[inline]
fn parse_until(value: &str) -> Result<Until, Error> {
    let start = parse_date_value(value)?;
    Ok(match start.domain {
        TimeDomain::Date => Until::Date(start.local.date()),
        TimeDomain::Utc => Until::Utc(Timestamp(start.local.unix_seconds())),
        TimeDomain::Floating | TimeDomain::Zoned => Until::Local(start.local),
    })
}

#[inline]
pub(super) fn parse_date_value(value: &str) -> Result<Start, Error> {
    let digits = value.as_bytes();
    let date = digits.first_chunk::<8>().ok_or(Error::InvalidRule)?;
    let date = decimal_digits(*date)?;
    let domain = match &digits[8..] {
        [] => TimeDomain::Date,
        [b'T' | b't', _, _, _, _, _, _] => TimeDomain::Floating,
        [b'T' | b't', _, _, _, _, _, _, b'Z' | b'z'] => TimeDomain::Utc,
        _ => return Err(Error::InvalidRule),
    };
    let clock = if domain == TimeDomain::Date {
        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "The low byte contributes only to the discarded first pair of a DATE clock.")]
        0
    } else {
        let mut bytes = *digits[7..]
            .first_chunk::<8>()
            .expect("validated clock length");
        bytes[..2].fill(b'0');
        decimal_digits(bytes)?
    };
    let [century, year, month, day] = decimal_pairs(date);
    let year = i32::from(century) * 100 + i32::from(year);
    let date = CivilDate::new(year, month, day).map_err(|DateError| Error::InvalidRule)?;
    let [_, hour, minute, second] = decimal_pairs(clock);
    let second = if second == 60 { 59 } else { second };
    let local = CivilDateTime::from_date(date, hour, minute, second)
        .map_err(|DateError| Error::InvalidRule)?;
    Ok(Start::new(local, domain))
}

fn decimal_digits(bytes: [u8; 8]) -> Result<u64, Error> {
    // Each high nibble must be zero after removing the ASCII bias and
    // stay zero after adding six (so the low nibble is at most nine).
    let digits = u64::from_le_bytes(bytes) ^ 0x3030_3030_3030_3030;
    if (digits | digits.wrapping_add(0x0606_0606_0606_0606)) & 0xf0f0_f0f0_f0f0_f0f0 != 0 {
        return Err(Error::InvalidRule);
    }
    Ok(digits)
}

fn decimal_pairs(digits: u64) -> [u8; 4] {
    // Validated digit pairs cannot carry into a neighboring byte.
    let [a, _, b, _, c, _, d, _] = (digits * 10 + (digits >> 8)).to_le_bytes();
    [a, b, c, d]
}

fn decimal_pair(digits: [u8; 2]) -> u8 {
    // Both ASCII digits are validated before conversion.
    (digits[0] - b'0') * 10 + digits[1] - b'0'
}

impl FromStr for Rule {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl FromStr for Until {
    type Err = Error;

    #[inline]
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        parse_until(value)
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, SignedMask, Until, number, parse_until, signed_width, unsigned_width};
    use std::{format, str};

    #[test]
    fn dispatch_rejects_unknown_names_of_supported_lengths() {
        for name in ["WKSX", "BYDAX", "BYSETPOSX", "BYSETP0S", "BYMONTHDAX"] {
            assert_eq!(super::match_name(name), None, "{name}");
        }
        for name in ["YEARLX", "MINUTELX"] {
            assert_eq!(super::frequency(name), Err(Error::InvalidRule));
        }
    }

    #[test]
    fn every_packed_digit_lane_rejects_the_first_byte_above_nine() {
        for index in 0..8 {
            let mut bytes = *b"99999999";
            bytes[index] = b':';
            assert_eq!(
                super::decimal_digits(bytes),
                Err(Error::InvalidRule),
                "{index}"
            );
        }
        for text in [
            "FREQ=DAILY;UNTIL=99000101",
            "FREQ=DAILY;UNTIL=99991231T235959Z",
        ] {
            let rule = super::Rule::parse(text).expect("late century");
            assert_eq!(format!("{rule}"), text);
        }
    }

    #[test]
    fn signed_positions_across_words_agree_with_rank_selection() {
        for values in [
            [1_i32, 64, 65, 128, 255, 366],
            [-1, -64, -65, -128, -255, -366],
            [1, -64, 65, -128, 255, -366],
        ] {
            let mut mask = SignedMask::default();
            for value in values {
                mask.insert(value);
            }
            for total in [0_u32, 1, 63, 64, 65, 127, 128, 256, 366, 732] {
                for from in 0..=total + 1 {
                    let expected = values
                        .iter()
                        .filter(|value| value.unsigned_abs() <= total)
                        .map(|value| {
                            if value.is_positive() {
                                value.unsigned_abs() - 1
                            } else {
                                total - value.unsigned_abs()
                            }
                        })
                        .filter(|rank| *rank >= from)
                        .min();
                    assert_eq!(
                        mask.next_rank(from, total),
                        expected,
                        "{values:?}: {from}/{total}"
                    );
                }
            }
            for invalid in [i32::MIN, -384, 384, i32::MAX] {
                assert!(!mask.has(invalid));
            }
            for value in -400..=400 {
                assert_eq!(
                    mask.has(value),
                    values.contains(&value),
                    "{values:?}/{value}"
                );
            }
        }
    }

    #[test]
    fn until_validation_checks_each_date_and_clock_digit() {
        for value in ["19000229", "20240230", "00000101", "20241301", "20240100"] {
            assert_eq!(parse_until(value), Err(Error::InvalidRule), "{value}");
        }
        for value in ["20240101", "20240101T010203", "20240101T010203Z"] {
            assert!(parse_until(value).is_ok(), "{value}");
            let mut bytes = value.as_bytes().to_vec();
            for index in (0..8).chain(if value.len() == 8 { 8..8 } else { 9..15 }) {
                let original = bytes[index];
                for replacement in 0..=127_u8 {
                    if replacement.is_ascii_digit() {
                        continue;
                    }
                    bytes[index] = replacement;
                    let invalid = str::from_utf8(&bytes).expect("ASCII");
                    assert_eq!(parse_until(invalid), Err(Error::InvalidRule), "{invalid:?}");
                }
                bytes[index] = original;
            }
        }
        let local = crate::core::CivilDateTime::new(2024, 10, 21, 12, 34, 56).expect("date");
        assert_eq!(parse_until("20241021T123456"), Ok(Until::Local(local)));
        assert_eq!(
            parse_until("20241021T123456Z"),
            Ok(Until::Utc(crate::core::Timestamp(local.unix_seconds())))
        );
    }

    #[test]
    fn numeric_and_rank_boundaries_reject_unrepresentable_values() {
        for value in ["", "+1", "1x", "1234"] {
            assert_eq!(unsigned_width(value, 3), Err(Error::InvalidRule), "{value}");
        }
        for value in ["+31", "-31"] {
            assert_eq!(signed_width(value, 2), Ok(()), "{value}");
        }
        for value in ["", "+", "-", "1x", "2147483648", "-2147483648"] {
            assert_eq!(number(value), Err(Error::InvalidRule), "{value}");
        }
        assert_eq!(number("+2147483647"), Ok(i32::MAX));
        assert_eq!(number("-2147483647"), Ok(-i32::MAX));
        assert_eq!(parse_until("2024é101T010000"), Err(Error::InvalidRule));
        for value in ["1234567\u{e9}000000", "20240101\u{e9}00000"] {
            assert_eq!(parse_until(value), Err(Error::InvalidRule));
        }
        let mut mask = SignedMask::default();
        mask.insert(0);
        mask.insert(2);
        mask.insert(-1);
        mask.insert(366);
        assert!(!mask.has(384));
        assert!(!mask.has(-384));
        assert_eq!(mask.next_rank(0, 3), Some(1));
        assert_eq!(mask.next_rank(2, 3), Some(2));
        assert_eq!(mask.next_rank(3, 3), None);
        assert_eq!(mask.next_rank(0, 0), None);
    }
}

use super::{
    ParseError, Schedule,
    days::{DayCombination, Days},
    field::Field,
    years::Years,
};
use crate::core::{ParseField, input_offset};
use ::core::{iter, num::NonZeroU32};

/// Cron field order, weekday numbering, and day-combination rules.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Dialect {
    /// Five fields, with optional leading seconds and an optional trailing year.
    /// Sunday is 0 or 7.
    /// When both day fields are restricted, either field can match.
    /// A literal wildcard term, including `*/step`, in either field requires both day rules to match.
    Vixie,
    /// Six/seven fields with seconds and optional year. Sunday is 1.
    /// Exactly one of the day fields must be `?`.
    /// Years 1 through 9999 extend the common vendor range of 1970 through 2099.
    Quartz,
    /// Six fields: minute, hour, day, month, weekday, year. Sunday is 1.
    /// Exactly one of the day fields must be `?`. Seconds are always zero.
    /// Years are limited to the vendor range of 1970 through 2199, including `*`.
    AwsEventBridge,
    /// Five fields, with optional leading seconds and an optional trailing year.
    /// Sunday is 0 or 7.
    /// Both day fields must match.
    /// The dialect rejects `?`.
    /// Clock, month, and weekday ranges can wrap.
    /// Seeded `H` fields are supported.
    Cronos,
}

#[derive(Clone, Copy)]
enum Kind {
    Number,
    Month,
    Week(Dialect),
}

fn number(text: &str) -> Result<u32, ParseError> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ParseError::Syntax);
    }
    text.parse().map_err(|_error| ParseError::OutOfRange)
}

fn value(text: &str, kind: Kind) -> Result<u32, ParseError> {
    let names: &[&str] = match kind {
        Kind::Number => &[],
        Kind::Month => &[
            "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
        ],
        Kind::Week(_) => &["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"],
    };
    if let Some(index) = names
        .iter()
        .position(|name| text.eq_ignore_ascii_case(name))
    {
        let base = match kind {
            Kind::Week(Dialect::Vixie | Dialect::Cronos) => 0,
            _ => 1,
        };
        #[cfg_attr(
            target_pointer_width = "64",
            expect(
                clippy::cast_possible_truncation,
                reason = "The longest name table has twelve entries."
            )
        )]
        let index = index as u32;
        return Ok(index + base);
    }
    number(text)
}

fn range(
    text: &str,
    min: u32,
    max: u32,
    kind: Kind,
    wrap: bool,
) -> Result<(u32, u32, NonZeroU32, bool), ParseError> {
    let mut slash = text.split('/');
    let base = slash.next().unwrap_or_default();
    let step_text = slash.next();
    if slash.next().is_some() {
        return Err(ParseError::Syntax);
    }
    let step = step_text.map(number).transpose()?.unwrap_or(1);
    let step = NonZeroU32::new(step).ok_or(ParseError::OutOfRange)?;
    let wildcard = base == "*";
    let (start, end) = if wildcard {
        (min, max)
    } else if let Some((left, right)) = base.split_once('-') {
        (value(left, kind)?, value(right, kind)?)
    } else {
        let start = value(base, kind)?;
        (start, if step_text.is_some() { max } else { start })
    };
    if start < min || start > max || end < min || end > max || (start > end && !wrap) {
        return Err(ParseError::OutOfRange);
    }
    Ok((start, end, step, wildcard))
}

fn week_index(raw: u8, dialect: Dialect) -> u8 {
    if matches!(dialect, Dialect::Vixie | Dialect::Cronos) {
        raw % 7
    } else {
        raw - 1
    }
}

fn field(
    text: &str,
    min: u8,
    max: u8,
    kind: Kind,
    wrap: bool,
    seed: Option<(&[u8], u8)>,
) -> Result<Field, ParseError> {
    if
    // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "The general range parser expands a bare star to the same wildcard mask.")]
    text == "*" {
        let bits = if matches!(kind, Kind::Week(_)) {
            0x7f
        } else {
            ((1_u64 << (max + 1)) - 1) & (u64::MAX << min)
        };
        return Ok(Field {
            bits,
            wildcard: true,
        });
    }
    if let [digit @ b'0'..=b'9'] = text.as_bytes() {
        let raw = digit - b'0';
        if !(min..=max).contains(&raw) {
            return Err(ParseError::OutOfRange);
        }
        return Ok(Field::single(match kind {
            Kind::Week(dialect) => week_index(raw, dialect),
            _ => raw,
        }));
    }
    let mut result = Field::default();
    for term in text.split(',') {
        let (mut start, mut end, step, wildcard) = if term.starts_with(
            // #[gamma::skip(collection.reverse_array, tag = "equivalent", reason = "Prefix character alternatives are an unordered set.")]
            ['H', 'h'],
        ) {
            hashed(
                term,
                min,
                if matches!(kind, Kind::Week(Dialect::Cronos)) {
                    6
                } else {
                    max
                },
                seed,
            )?
        } else {
            range(term, u32::from(min), u32::from(max), kind, wrap)?
        };
        let step = step.get();
        let mut ceiling = u32::from(max);
        if matches!(kind, Kind::Week(Dialect::Cronos)) {
            ceiling = 6;
            if start == 0 && end == 7 {
                end = 6;
            } else {
                // #[gamma::skip(stmt.delete_assign, literal.int_increment, tag = "equivalent", reason = "Validated Cronos weekdays are zero through seven, and the subsequent width-seven arithmetic normalizes both endpoints again.")]
                start %= 7;
                // #[gamma::skip(stmt.delete_assign, literal.int_increment, tag = "equivalent", reason = "Validated Cronos weekdays are zero through seven, and the subsequent width-seven arithmetic normalizes both endpoints again.")]
                end %= 7;
            }
        }
        result.wildcard |= wildcard;
        let width = ceiling - u32::from(min) + 1;
        let distance = (end + width - start) % width;
        let mut offset = 0;
        loop {
            let raw = u32::from(min) + (start - u32::from(min) + offset) % width;
            #[expect(
                clippy::cast_possible_truncation,
                reason = "The validated range is bounded by a u8 field maximum."
            )]
            let byte = raw as u8;
            let index = match kind {
                Kind::Week(dialect) => week_index(byte, dialect),
                _ => byte,
            };
            result.bits |= 1 << index;
            // #[gamma::skip(arith.sub_to_add, cond.always_false, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            if step > distance - offset {
                // #[gamma::skip(loop.break_to_continue, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                break;
            }
            // #[gamma::skip(assign.add_to_mul, stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            offset += step;
        }
    }
    Ok(result)
}

fn day_month(text: &str, days: &mut Days, seed: Option<(&[u8], u8)>) -> Result<(), ParseError> {
    if text == "?" {
        days.unspecified_month = true;
        return Ok(());
    }
    for term in text.split(',') {
        if term.eq_ignore_ascii_case("LW") {
            days.last_weekday = true;
        } else if term.eq_ignore_ascii_case("L") {
            days.last_offsets |= 1;
        } else if let Some(offset) = term.strip_prefix("L-").or_else(|| term.strip_prefix("l-")) {
            let offset = number(offset)?;
            if offset > 30 {
                return Err(ParseError::OutOfRange);
            }
            days.last_offsets |= 1 << offset;
        } else if term.ends_with(
            // #[gamma::skip(collection.reverse_array, tag = "equivalent", reason = "Suffix alternatives are an unordered set of two distinct letters.")]
            ['W', 'w'],
        ) {
            let target = number(&term[..term.len() - 1])?;
            if !(1..=31).contains(&target) {
                return Err(ParseError::OutOfRange);
            }
            days.nearest |= 1 << target;
        } else {
            let max = if term.starts_with(
                // #[gamma::skip(collection.reverse_array, tag = "equivalent", reason = "Prefix character alternatives are an unordered set.")]
                ['H', 'h'],
            ) {
                28
            } else {
                31
            };
            let parsed = field(term, 1, max, Kind::Number, false, seed)?;
            days.month.bits |= parsed.bits;
            days.month.wildcard |= parsed.wildcard;
        }
    }
    Ok(())
}

fn day_week(
    text: &str,
    days: &mut Days,
    dialect: Dialect,
    seed: Option<(&[u8], u8)>,
) -> Result<(), ParseError> {
    if text == "?" {
        days.unspecified_week = true;
        return Ok(());
    }
    let (min, max): (u8, u8) = if matches!(dialect, Dialect::Vixie | Dialect::Cronos) {
        (0, 7)
    } else {
        (1, 7)
    };
    for term in text.split(',') {
        let special = if let Some((left, right)) = term.split_once('#') {
            Some((left, Some(number(right)?)))
        } else if term.ends_with(
            // #[gamma::skip(collection.reverse_array, tag = "equivalent", reason = "Suffix alternatives are an unordered set of two distinct letters.")]
            ['L', 'l'],
        ) {
            Some((&term[..term.len() - 1], None))
        } else {
            None
        };
        if let Some((left, nth)) = special {
            let raw = value(left, Kind::Week(dialect))?;
            if raw < u32::from(min) || raw > u32::from(max) {
                return Err(ParseError::OutOfRange);
            }
            #[expect(
                clippy::cast_possible_truncation,
                reason = "The preceding bounds check limits weekday values to seven."
            )]
            let index = week_index(raw as u8, dialect);
            if let Some(nth) = nth {
                if !(1..=5).contains(&nth) {
                    return Err(ParseError::OutOfRange);
                }
                days.nth_week[usize::from(index)] |= 1 << (nth - 1);
            } else {
                days.last_week |= 1 << index;
            }
        } else {
            let parsed = field(
                term,
                min,
                max,
                Kind::Week(dialect),
                matches!(dialect, Dialect::Cronos | Dialect::Quartz),
                seed,
            )?;
            days.week.bits |= parsed.bits;
            days.week.wildcard |= parsed.wildcard;
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn malformed_fields_are_not_wildcards() {
    for invalid in ["", "xyzzy"] {
        field(invalid, 0, 59, Kind::Number, false, None).expect_err("bad minute");
        years(invalid, Dialect::Quartz).expect_err("bad year");
    }
}

fn years(text: &str, dialect: Dialect) -> Result<Years, ParseError> {
    // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "The general range parser expands a bare star to the same wildcard mask.")]
    if text == "*" && dialect != Dialect::AwsEventBridge {
        return Ok(Years::all());
    }
    let mut result = Years::empty(text != "*");
    let (min, max) = if dialect == Dialect::AwsEventBridge {
        (1970, 2199)
    } else {
        (1, crate::core::MAX_YEAR.into())
    };
    for term in text.split(',') {
        let (start, end, step, wildcard) = range(term, min, max, Kind::Number, false)?;
        result.wildcard |= wildcard;
        result.insert_range(
            usize::try_from(start).unwrap_or_default(),
            usize::try_from(end).unwrap_or_default(),
            usize::try_from(step.get()).unwrap_or(
                // #[gamma::skip(expr.decrement, tag = "equivalent", reason = "Validated year strides fit usize, so this conversion fallback is unreachable.")]
                usize::MAX,
            ),
        );
    }
    Ok(result)
}

pub(super) fn parse(input: &str, dialect: Dialect) -> Result<Schedule, ParseError> {
    parse_seeded(input, dialect, None)
}

pub(super) fn parse_seeded(
    input: &str,
    dialect: Dialect,
    seed: Option<&[u8]>,
) -> Result<Schedule, ParseError> {
    if input.len() > 65_536 {
        return Err(ParseError::InputTooLong.at(ParseField::Expression, 65_536));
    }
    if !input.is_ascii() {
        return Err(ParseError::Syntax.at(
            ParseField::Expression,
            input.bytes().position(|byte| !byte.is_ascii()).unwrap_or(
                // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "The preceding non-ASCII guard guarantees that position finds a byte.")]
                0,
            ),
        ));
    }
    let source = input;
    let input = input.trim();
    if input.starts_with('@') {
        if input == "@reboot" {
            return Ok(Schedule::reboot(dialect));
        }
        let (minute, hour, dom, month, dow) = match input {
            "@hourly" => ("0", "*", "*", "*", "*"),
            "@daily" | "@midnight" => ("0", "0", "*", "*", "*"),
            "@weekly" => ("0", "0", "*", "*", "SUN"),
            "@monthly" => ("0", "0", "1", "*", "*"),
            "@yearly" | "@annually" => ("0", "0", "1", "1", "*"),
            _ => {
                return Err(
                    ParseError::Macro.at(ParseField::Expression, input_offset(source, input))
                );
            }
        };
        let (dom, dow) = if matches!(dialect, Dialect::Vixie | Dialect::Cronos) {
            (dom, dow)
        } else if input == "@weekly" {
            ("?", dow)
        } else {
            (dom, "?")
        };
        return build(
            ["0", minute, hour, dom, month, dow, "*"],
            dialect,
            dialect == Dialect::Quartz,
            seed,
            source,
        );
    }
    let mut fields = <[&str; 7]>::default();
    let mut count = 0;
    for part in input.split_ascii_whitespace() {
        if count == fields.len() {
            return Err(
                ParseError::FieldCount.at(ParseField::Expression, input_offset(source, part))
            );
        }
        fields[count] = part;
        count += 1;
    }
    let (normalized, seconds) = match (dialect, count) {
        (Dialect::Vixie | Dialect::Cronos, 5) => (
            [
                "0", fields[0], fields[1], fields[2], fields[3], fields[4], "*",
            ],
            false,
        ),
        (Dialect::Vixie | Dialect::Quartz | Dialect::Cronos, 6) => (
            [
                fields[0], fields[1], fields[2], fields[3], fields[4], fields[5], "*",
            ],
            true,
        ),
        (Dialect::Vixie | Dialect::Quartz | Dialect::Cronos, 7) => (fields, true),
        (Dialect::AwsEventBridge, 6) => (
            [
                "0", fields[0], fields[1], fields[2], fields[3], fields[4], fields[5],
            ],
            false,
        ),
        _ => return Err(ParseError::FieldCount.at(ParseField::Expression, source.len())),
    };
    build(normalized, dialect, seconds, seed, source)
}

fn build(
    fields: [&str; 7],
    dialect: Dialect,
    seconds: bool,
    seed: Option<&[u8]>,
    source: &str,
) -> Result<Schedule, ParseError> {
    let names = [
        ParseField::CronSecond,
        ParseField::CronMinute,
        ParseField::CronHour,
        ParseField::CronDayOfMonth,
        ParseField::CronMonth,
        ParseField::CronDayOfWeek,
        ParseField::CronYear,
    ];
    let context = |error: ParseError, index: usize| {
        error.at(names[index], input_offset(source, fields[index]))
    };
    for (index, field) in fields.iter().enumerate() {
        if (index == 6 || dialect != Dialect::Cronos)
            && field
                .as_bytes()
                .split(|&b| b == b',')
                .any(|term| matches!(term.first(), Some(b'H' | b'h')))
        {
            return Err(context(ParseError::Unsupported, index));
        }
    }
    let seeded = |index| seed.map(|seed| (seed, index));
    let mut days = Days::default();
    day_month(fields[3], &mut days, seeded(3)).map_err(|error| context(error, 3))?;
    day_week(fields[5], &mut days, dialect, seeded(5)).map_err(|error| context(error, 5))?;
    days.combination = if dialect == Dialect::Cronos {
        DayCombination::And
    } else {
        DayCombination::Or
    };
    validate_days(days, dialect).map_err(|error| context(error, 5))?;
    let wrap = matches!(dialect, Dialect::Cronos | Dialect::Quartz);
    Ok(Schedule {
        dialect,
        seconds,
        reboot: false,
        second: field(fields[0], 0, 59, Kind::Number, wrap, seeded(0))
            .map_err(|error| context(error, 0))?,
        minute: field(fields[1], 0, 59, Kind::Number, wrap, seeded(1))
            .map_err(|error| context(error, 1))?,
        hour: field(fields[2], 0, 23, Kind::Number, wrap, seeded(2))
            .map_err(|error| context(error, 2))?,
        month: field(fields[4], 1, 12, Kind::Month, wrap, seeded(4))
            .map_err(|error| context(error, 4))?,
        days,
        years: years(fields[6], dialect).map_err(|error| context(error, 6))?,
    })
}

pub(super) fn validate_days(days: Days, dialect: Dialect) -> Result<(), ParseError> {
    let invalid = if matches!(dialect, Dialect::Vixie | Dialect::Cronos) {
        days.unspecified_month || days.unspecified_week
    } else {
        days.unspecified_month == days.unspecified_week
    };
    if invalid {
        return Err(ParseError::DayRule);
    }
    Ok(())
}

fn hashed(
    text: &str,
    min: u8,
    max: u8,
    seed: Option<(&[u8], u8)>,
) -> Result<(u32, u32, NonZeroU32, bool), ParseError> {
    let (seed, index) = seed.ok_or(ParseError::MissingSeed)?;
    let mut parts = text[1..].split('/');
    let base = parts.next().unwrap_or_default();
    let step = parts.next().map(number).transpose()?;
    if parts.next().is_some() {
        return Err(ParseError::Syntax);
    }
    let (low, high) = if base.is_empty() {
        (u32::from(min), u32::from(max))
    } else {
        let inside = base
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .ok_or(ParseError::Syntax)?;
        let (a, b) = inside.split_once('-').ok_or(ParseError::Syntax)?;
        (number(a)?, number(b)?)
    };
    if low < u32::from(min) || high > u32::from(max) || low > high {
        return Err(ParseError::OutOfRange);
    }
    let width = high - low + 1;
    let stride = NonZeroU32::new(step.unwrap_or(
        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Without an explicit step, the returned end equals start and the stride is never used.")]
        1,
    ))
    .ok_or(ParseError::OutOfRange)?;
    if step.is_some_and(|s| s > width) {
        return Err(ParseError::OutOfRange);
    }
    let mut hash = 14_695_981_039_346_656_037_u64;
    for byte in seed.iter().copied().chain(iter::once(index)) {
        hash = (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211);
    }
    let modulus = step.unwrap_or(width);
    let start = low +
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The remainder is less than the validated u32 field width or step.")]
        u32::try_from(hash % u64::from(modulus)).map_err(|_error| ParseError::OutOfRange)?;
    Ok((
        start,
        if step.is_some() { high } else { start },
        stride,
        false,
    ))
}

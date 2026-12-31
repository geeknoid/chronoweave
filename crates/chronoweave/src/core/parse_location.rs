use ::core::fmt;

/// The cron field or RFC property associated with a parsing error.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum ParseField {
    /// Whole cron expression.
    Expression,
    /// Cron seconds.
    CronSecond,
    /// Cron minutes.
    CronMinute,
    /// Cron hours.
    CronHour,
    /// Cron day of month.
    CronDayOfMonth,
    /// Cron month.
    CronMonth,
    /// Cron day of week.
    CronDayOfWeek,
    /// Cron year.
    CronYear,
    /// FREQ.
    Frequency,
    /// INTERVAL.
    Interval,
    /// COUNT.
    Count,
    /// UNTIL.
    Until,
    /// BYSECOND.
    BySecond,
    /// BYMINUTE.
    ByMinute,
    /// BYHOUR.
    ByHour,
    /// BYDAY.
    ByDay,
    /// BYMONTHDAY.
    ByMonthDay,
    /// BYYEARDAY.
    ByYearDay,
    /// BYWEEKNO.
    ByWeekNumber,
    /// BYMONTH.
    ByMonth,
    /// BYSETPOS.
    BySetPosition,
    /// WKST.
    WeekStart,
    /// DTSTART.
    DtStart,
    /// RDATE.
    Rdate,
    /// EXDATE.
    Exdate,
    /// TZID.
    TimeZone,
    /// Unknown property, malformed property name, or whole-rule combination.
    Property,
}

impl fmt::Display for ParseField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Expression => "expression",
            Self::CronSecond => "seconds",
            Self::CronMinute => "minutes",
            Self::CronHour => "hours",
            Self::CronDayOfMonth => "day of month",
            Self::CronMonth => "month",
            Self::CronDayOfWeek => "day of week",
            Self::CronYear => "year",
            Self::Frequency => "FREQ",
            Self::Interval => "INTERVAL",
            Self::Count => "COUNT",
            Self::Until => "UNTIL",
            Self::BySecond => "BYSECOND",
            Self::ByMinute => "BYMINUTE",
            Self::ByHour => "BYHOUR",
            Self::ByDay => "BYDAY",
            Self::ByMonthDay => "BYMONTHDAY",
            Self::ByYearDay => "BYYEARDAY",
            Self::ByWeekNumber => "BYWEEKNO",
            Self::ByMonth => "BYMONTH",
            Self::BySetPosition => "BYSETPOS",
            Self::WeekStart => "WKST",
            Self::DtStart => "DTSTART",
            Self::Rdate => "RDATE",
            Self::Exdate => "EXDATE",
            Self::TimeZone => "TZID",
            Self::Property => "property",
        })
    }
}

/// A field and zero-based UTF-8 byte position.
///
/// Folded text positions refer to the unfolded input.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ParseLocation {
    /// The affected field.
    pub field: ParseField,
    /// Its byte position.
    pub offset: usize,
}

#[cfg(any(feature = "cron", feature = "rrule"))]
pub(crate) fn input_offset(input: &str, part: &str) -> usize {
    part.as_ptr()
        .addr()
        .saturating_sub(input.as_ptr().addr())
        .min(input.len())
}

#[cfg(all(test, any(feature = "cron", feature = "rrule")))]
mod tests {
    #[test]
    fn input_offsets_clamp_slices_before_and_after_the_input() {
        let storage = "beforeINPUTafter";
        let input = &storage[6..11];
        for (part, expected) in [
            (&storage[..6], 0),
            (&storage[6..8], 0),
            (&storage[9..11], 3),
            (&storage[11..], 5),
            (&storage[12..], 5),
        ] {
            assert_eq!(super::input_offset(input, part), expected);
        }
    }
}

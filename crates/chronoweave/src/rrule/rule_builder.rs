use super::rule::{
    COUNT, DAY, FREQ, HOUR, INTERVAL, MINUTE, MONTH, MONTHDAY, SECOND, SETPOS, SignedMask, UNTIL,
    WEEKNO, WKST, YEARDAY,
};
use super::{Error, Frequency, Rule, Until};
use crate::core::{CivilDateTime, Weekday};

/// A supported numeric RFC 5545 BY filter.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RuleField {
    /// BYSECOND.
    Second,
    /// BYMINUTE.
    Minute,
    /// BYHOUR.
    Hour,
    /// BYMONTH.
    Month,
    /// BYMONTHDAY.
    MonthDay,
    /// BYYEARDAY.
    YearDay,
    /// BYWEEKNO.
    WeekNumber,
    /// BYSETPOS.
    SetPosition,
}
impl RuleField {
    pub(super) const fn bit(self) -> u16 {
        match self {
            Self::Second => SECOND,
            Self::Minute => MINUTE,
            Self::Hour => HOUR,
            Self::Month => MONTH,
            Self::MonthDay => MONTHDAY,
            Self::YearDay => YEARDAY,
            Self::WeekNumber => WEEKNO,
            Self::SetPosition => SETPOS,
        }
    }
}

/// A weekday with an optional position counted from the start or end of a period.
///
/// An ordinal of 1 means the first occurrence, and -1 means the last.
/// Supported ordinals are -53 through 53, excluding zero.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ByDay {
    /// Gregorian weekday.
    pub weekday: Weekday,
    /// A position counted from the start if positive, or from the end if negative.
    pub ordinal: Option<i8>,
}

/// Build a recurrence rule from typed values instead of RRULE text.
///
/// Use this builder for scheduling forms or structured configuration.
/// Call [`Self::build`] after setting the fields you need.
/// Construction does not allocate.
///
/// This example selects the last Monday-to-Friday day of each month:
///
/// ```
/// use chronoweave::{
///     core::{CivilDateTime, Utc, Weekday},
///     rrule::{ByDay, Frequency, RuleBuilder, RuleField, Start, TimeDomain},
/// };
///
/// let weekdays = [
///     Weekday::Monday, Weekday::Tuesday, Weekday::Wednesday,
///     Weekday::Thursday, Weekday::Friday,
/// ].map(|weekday| ByDay { weekday, ordinal: None });
/// let mut builder = RuleBuilder::new(Frequency::Monthly);
/// builder.by_day(&weekdays)?.filter(RuleField::SetPosition, &[-1])?;
/// let rule = builder.build()?;
/// let start = Start::new(CivilDateTime::new(2024, 1, 1, 9, 0, 0)?, TimeDomain::Utc);
/// let first = rule.cursor(start, &Utc)?.next().transpose()?.expect("monthly occurrence");
/// assert_eq!(first.local, CivilDateTime::new(2024, 1, 31, 9, 0, 0)?);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct RuleBuilder {
    rule: Rule,
}
impl RuleBuilder {
    /// Create a rule with the chosen frequency, an interval of 1, and Monday as WKST.
    #[must_use]
    pub fn new(frequency: Frequency) -> Self {
        Self {
            rule: Rule {
                frequency,
                interval: 1,
                count: None,
                until: None,
                present: FREQ,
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
            },
        }
    }
    /// Edit an existing rule and retain which filters were explicitly supplied.
    #[must_use]
    pub const fn from_rule(rule: Rule) -> Self {
        Self { rule }
    }
    /// Set a positive interval.
    ///
    /// # Errors
    /// Rejects zero.
    pub fn interval(&mut self, value: u32) -> Result<&mut Self, Error> {
        if value == 0 {
            return Err(Error::InvalidRule);
        }
        self.rule.interval = value;
        self.rule.present |= INTERVAL;
        Ok(self)
    }
    /// Set or remove COUNT. COUNT/UNTIL conflicts are rejected by `build`.
    ///
    /// # Errors
    /// Rejects zero.
    pub fn count(&mut self, value: Option<u32>) -> Result<&mut Self, Error> {
        if value == Some(0) {
            return Err(Error::InvalidRule);
        }
        self.rule.count = value;
        self.rule.present = (self.rule.present & !COUNT)
            | if value.is_some() {
                COUNT
            } else {
                // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Bit one is FREQ, which every builder already sets and preserves.")]
                0
            };
        Ok(self)
    }
    /// Set or remove inclusive UNTIL.
    ///
    /// # Errors
    /// Rejects UTC instants outside the supported civil calendar.
    pub fn until(&mut self, value: Option<Until>) -> Result<&mut Self, Error> {
        if let Some(Until::Utc(t)) = value {
            CivilDateTime::from_unix_seconds(t.0).map_err(|_error| Error::InvalidRule)?;
        }
        self.rule.until = value;
        self.rule.present = (self.rule.present & !UNTIL)
            | if value.is_some() {
                UNTIL
            } else {
                // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Bit one is FREQ, which every builder already sets and preserves.")]
                0
            };
        Ok(self)
    }
    /// Set explicit WKST.
    pub fn week_start(&mut self, weekday: Weekday) -> &mut Self {
        self.rule.wkst = i64::from(weekday as u8);
        self.rule.present |= WKST;
        self
    }
    /// Replace a numeric BY list. An invalid list leaves the builder unchanged.
    ///
    /// # Errors
    /// Rejects empty lists, zero signed positions and invalid ranges.
    /// Second 60 uses the RFC fallback to second 59.
    pub fn filter(&mut self, field: RuleField, values: &[i16]) -> Result<&mut Self, Error> {
        if values.is_empty() {
            return Err(Error::InvalidRule);
        }
        let (low, high, signed) = match field {
            RuleField::Second | RuleField::Minute => (0, 59, false),
            RuleField::Hour => (0, 23, false),
            RuleField::Month => (1, 12, false),
            RuleField::MonthDay => (-31, 31, true),
            RuleField::WeekNumber => (-53, 53, true),
            _ => (-366, 366, true),
        };
        let mut mask = 0;
        let mut positions = SignedMask::default();
        for &n in values {
            let n = if field == RuleField::Second && n == 60 {
                59
            } else {
                n
            };
            if n < low || n > high || signed && n == 0 {
                return Err(Error::InvalidRule);
            }
            if signed {
                positions.insert(i32::from(n));
            } else {
                mask |= 1 << n;
            }
        }
        match field {
            RuleField::Second => self.rule.second = mask,
            RuleField::Minute => self.rule.minute = mask,
            RuleField::Hour => self.rule.hour = mask,
            RuleField::Month => self.rule.month = mask,
            RuleField::MonthDay => self.rule.monthday = positions.short(),
            RuleField::YearDay => self.rule.yearday = positions,
            RuleField::WeekNumber => self.rule.weekno = positions.short(),
            RuleField::SetPosition => self.rule.setpos = positions,
        }
        self.rule.present |= field.bit();
        Ok(self)
    }
    /// Replace BYDAY. An invalid list leaves the builder unchanged.
    ///
    /// # Errors
    /// Rejects empty lists and ordinals outside nonzero -53..=53.
    pub fn by_day(&mut self, values: &[ByDay]) -> Result<&mut Self, Error> {
        if values.is_empty() {
            return Err(Error::InvalidRule);
        }
        let mut day = [SignedMask::default(); 7];
        let mut weekdays = 0;
        let mut ordinal = false;
        for value in values {
            let w = value.weekday as usize;
            if let Some(n) = value.ordinal {
                if n == 0 || !(-53..=53).contains(&n) {
                    return Err(Error::InvalidRule);
                }
                day[w].insert(i32::from(n));
                ordinal = true;
            } else {
                weekdays |= 1 << w;
            }
        }
        self.rule.day = day;
        self.rule.weekdays = weekdays;
        self.rule.ordinal = ordinal;
        self.rule.present |= DAY;
        Ok(self)
    }
    /// Remove a numeric filter.
    pub fn clear(&mut self, field: RuleField) -> &mut Self {
        self.rule.present &= !field.bit();
        match field {
            RuleField::Second => self.rule.second = 0,
            RuleField::Minute => self.rule.minute = 0,
            RuleField::Hour => self.rule.hour = 0,
            RuleField::Month => self.rule.month = 0,
            RuleField::MonthDay => self.rule.monthday = SignedMask::default(),
            RuleField::YearDay => self.rule.yearday = SignedMask::default(),
            RuleField::WeekNumber => self.rule.weekno = SignedMask::default(),
            RuleField::SetPosition => self.rule.setpos = SignedMask::default(),
        }
        self
    }
    /// Remove BYDAY.
    pub fn clear_by_day(&mut self) -> &mut Self {
        self.rule.present &= !DAY;
        self.rule.ordinal = false;
        self.rule.weekdays = 0;
        self.rule.day = [SignedMask::default(); 7];
        self
    }
    /// Inspect fields before validation without obtaining an iterable rule.
    /// Call [`Self::build`] to validate the rule before querying it.
    #[must_use]
    pub const fn rule(&self) -> RuleView<'_> {
        RuleView { rule: &self.rule }
    }
    /// Finish the rule and reject combinations that RFC 5545 prohibits.
    ///
    /// # Errors
    /// Rejects prohibited frequency/filter and COUNT/UNTIL combinations.
    pub fn build(self) -> Result<Rule, Error> {
        self.rule.validate(self.rule.ordinal)?;
        Ok(self.rule)
    }
}

/// A read-only view of builder fields. It cannot create a recurrence cursor.
///
/// ```compile_fail
/// use chronoweave::{
///     core::{CivilDateTime, Utc},
///     rrule::{Frequency, RuleBuilder, Start, TimeDomain},
/// };
/// let builder = RuleBuilder::new(Frequency::Daily);
/// let start = Start::new(CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date"), TimeDomain::Utc);
/// builder.rule().cursor(start, &Utc);
/// ```
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct RuleView<'a> {
    rule: &'a Rule,
}

impl<'a> RuleView<'a> {
    /// Configured recurrence frequency.
    #[must_use]
    pub const fn frequency(self) -> Frequency {
        self.rule.frequency()
    }

    /// Configured interval.
    #[must_use]
    pub const fn interval(self) -> u32 {
        self.rule.interval()
    }

    /// Configured COUNT.
    #[must_use]
    pub const fn count(self) -> Option<u32> {
        self.rule.count()
    }

    /// Configured UNTIL.
    #[must_use]
    pub const fn until(self) -> Option<Until> {
        self.rule.until()
    }

    /// Effective WKST.
    #[must_use]
    pub fn week_start(self) -> Weekday {
        self.rule.week_start()
    }

    /// Explicit numeric filter values.
    pub fn values(self, field: RuleField) -> impl Iterator<Item = i16> + 'a {
        self.rule.values(field)
    }

    /// Explicit BYDAY values.
    pub fn by_days(self) -> impl Iterator<Item = ByDay> + 'a {
        self.rule.by_days()
    }
}

impl Rule {
    /// Iterate the explicitly supplied values of a numeric BY filter in ascending order.
    ///
    /// An omitted filter returns no values.
    pub fn values(&self, field: RuleField) -> impl Iterator<Item = i16> + '_ {
        (
            // #[gamma::skip(expr.decrement, literal.int_increment, tag = "equivalent", reason = "Validated numeric filters have no signed values outside minus 366 through 366.")]
            -366_i16..=366
        )
            .filter(move |n| {
                if
                // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "An omitted filter has an empty numeric or signed mask, which the remaining predicate rejects.")]
                !self.has(field.bit()) {
                    return false;
                }
                match field {
                    RuleField::Second | RuleField::Minute | RuleField::Hour | RuleField::Month => {
                        let mask = match field {
                            RuleField::Second => self.second,
                            RuleField::Minute => self.minute,
                            RuleField::Hour => self.hour,
                            _ => self.month,
                        };
                        (0..
                        // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "Validated clock and month masks never contain bit sixty-three.")]
                        64)
                            .contains(n)
                            && mask & (1 << n) != 0
                    }
                    RuleField::MonthDay => self.monthday.has(i32::from(*n)),
                    RuleField::YearDay => self.yearday.has(i32::from(*n)),
                    RuleField::WeekNumber => self.weekno.has(i32::from(*n)),
                    RuleField::SetPosition => self.setpos.has(i32::from(*n)),
                }
            })
    }
    /// BYDAY values in weekday then ordinal order. Omitted BYDAY is empty.
    pub fn by_days(&self) -> impl Iterator<Item = ByDay> + '_ {
        (0_u8..7).flat_map(move |w| {
            (
                // #[gamma::skip(expr.decrement, literal.int_increment, tag = "equivalent", reason = "Validated BYDAY ordinal masks contain no values outside minus 53 through 53.")]
                -53_i8..=53
            )
                .filter(move |n| {
                    // #[gamma::skip(logical.and_remove_left, tag = "equivalent", reason = "When BYDAY is omitted, both its weekday mask and its ordinal masks are empty.")]
                    self.has(DAY)
                        && if *n == 0 {
                            self.weekdays & (1 << w) != 0
                        } else {
                            self.day[usize::from(w)].has(i32::from(*n))
                        }
                })
                .map(move |n| ByDay {
                    weekday: Weekday::from_monday_index(w).unwrap_or(Weekday::Monday),
                    ordinal: (n != 0).then_some(n),
                })
        })
    }
    /// Effective week start.
    #[must_use]
    pub fn week_start(&self) -> Weekday {
        Weekday::from_monday_index(u8::try_from(self.wkst).unwrap_or_default())
            .unwrap_or(Weekday::Monday)
    }
}

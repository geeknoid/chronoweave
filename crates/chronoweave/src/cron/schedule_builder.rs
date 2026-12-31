use super::{
    Dialect, ParseError, Schedule,
    days::{DayCombination, Days},
    field::Field,
    parser,
    years::Years,
};
use ::core::iter;
use ::core::num::NonZeroU16;

/// A field to set or inspect in a cron schedule.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CronField {
    /// Seconds.
    Second,
    /// Minutes.
    Minute,
    /// Hours.
    Hour,
    /// Days of month.
    DayOfMonth,
    /// Months.
    Month,
    /// Weekdays, in the selected dialect's numbering.
    DayOfWeek,
    /// Calendar years.
    Year,
}

/// A numeric value, wildcard, range, or day modifier for a cron field.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FieldValue {
    /// Literal `*`.
    Any,
    /// A stepped wildcard that retains the dialect's wildcard day-matching rules.
    Every(NonZeroU16),
    /// A single numeric value.
    Value(u16),
    /// Inclusive range with a positive step.
    Range {
        /// First value.
        start: u16,
        /// Last value.
        end: u16,
        /// Step through the range, including across a permitted wrap.
        step: NonZeroU16,
    },
    /// Whole-field `?`.
    Unspecified,
    /// `L` or `L-offset`, with offsets 0..=30.
    LastDay(u8),
    /// Nearest weekday to a day 1..=31.
    NearestWeekday(u8),
    /// Last Monday-to-Friday day of the month.
    LastWeekday,
    /// Last occurrence of a weekday.
    LastInWeek(u8),
    /// Nth weekday, with ranks 1..=5.
    NthWeekday {
        /// Dialect-numbered weekday.
        weekday: u8,
        /// Rank in the month.
        nth: u8,
    },
}

/// Build a cron schedule from typed values instead of expression text.
///
/// Use this builder for scheduling forms or structured configuration.
/// Construction does not allocate.
/// Call [`Self::build`] after replacing the fields you need.
///
/// This example builds a daily 09:00 schedule from typed form values:
///
/// ```
/// use chronoweave::{
///     core::CivilDateTime,
///     cron::{CronField, Dialect, FieldValue, ScheduleBuilder},
/// };
///
/// let mut builder = ScheduleBuilder::new(Dialect::Vixie);
/// builder.field(CronField::Hour, &[FieldValue::Value(9)])?;
/// builder.field(CronField::Minute, &[FieldValue::Value(0)])?;
/// let schedule = builder.build()?;
/// assert!(schedule.matches(CivilDateTime::new(2024, 1, 1, 9, 0, 0)?));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ScheduleBuilder {
    schedule: Schedule,
}

impl ScheduleBuilder {
    /// Edit an existing specification while preserving its dialect and precision.
    #[must_use]
    pub const fn from_schedule(schedule: Schedule) -> Self {
        Self { schedule }
    }

    /// Create an `@reboot` startup event with no timed occurrences.
    #[must_use]
    pub fn startup(dialect: Dialect) -> Self {
        Self {
            schedule: Schedule::reboot(dialect),
        }
    }
    /// Start with wildcard fields and zero seconds.
    ///
    /// Quartz enables seconds and leaves weekday unspecified. AWS leaves
    /// weekday unspecified and limits years to 1970..=2199.
    #[must_use]
    pub fn new(dialect: Dialect) -> Self {
        let mut schedule = Schedule::reboot(dialect);
        schedule.reboot = false;
        schedule.seconds = dialect == Dialect::Quartz;
        schedule.minute = full(0, 59);
        schedule.hour = full(0, 23);
        schedule.month = full(1, 12);
        schedule.days.month = full(1, 31);
        schedule.days.week = full(0, 6);
        schedule.days.combination = if dialect == Dialect::Cronos {
            DayCombination::And
        } else {
            DayCombination::Or
        };
        schedule.days.unspecified_week =
            matches!(dialect, Dialect::Quartz | Dialect::AwsEventBridge);
        if schedule.days.unspecified_week {
            schedule.days.week = Field::default();
        }
        if dialect == Dialect::AwsEventBridge {
            schedule.years = Years::empty(false);
            schedule.years.wildcard = true;
            schedule.years.insert_range(1970, 2199, 1);
        }
        Self { schedule }
    }

    /// Replace one field with a typed list.
    ///
    /// A failed replacement leaves the builder unchanged.
    /// [`Self::build`] checks day-field combinations after you finish editing both fields.
    /// Startup schedules reject field edits.
    /// Setting a year also enables the seconds field, except in AWS expressions.
    ///
    /// # Errors
    /// Rejects startup edits, empty lists, misplaced modifiers, invalid values and wraps.
    pub fn field(
        &mut self,
        field: CronField,
        values: &[FieldValue],
    ) -> Result<&mut Self, ParseError> {
        if self.schedule.reboot {
            return Err(ParseError::Unsupported);
        }
        if values.is_empty() {
            return Err(ParseError::Syntax);
        }
        let dialect = self.schedule.dialect;
        let mut days = self.schedule.days;
        let (min, max) = bounds(field, dialect);
        let mut compiled = Field::default();
        let mut years =
            (field == CronField::Year).then(|| Years::empty(values != [FieldValue::Any]));
        if field == CronField::DayOfMonth {
            days.unspecified_month = false;
            days.last_offsets = 0;
            days.nearest = 0;
            days.last_weekday = false;
        }
        if field == CronField::DayOfWeek {
            days.unspecified_week = false;
            days.last_week = 0;
            days.nth_week = [0; 7];
        }
        for &value in values {
            let Some((start, end, step)) = value_range(
                value,
                dialect,
                &mut days,
                field,
                &mut compiled,
                values.len(),
            )?
            else {
                continue;
            };
            if start < min || start > max || end < min || end > max {
                return Err(ParseError::OutOfRange);
            }
            let wrap = matches!(dialect, Dialect::Cronos | Dialect::Quartz)
                && matches!(
                    field,
                    CronField::Second
                        | CronField::Minute
                        | CronField::Hour
                        | CronField::Month
                        | CronField::DayOfWeek
                );
            if start > end && !wrap {
                return Err(ParseError::OutOfRange);
            }
            let (start, end, max) = if field == CronField::DayOfWeek && dialect == Dialect::Cronos {
                if start == 0 && end == 7 {
                    (
                        0, 6,
                        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "The normalized range 0..=6 never wraps, so widths seven and eight emit the same weekdays.")]
                        6,
                    )
                } else {
                    (
                        start %
                            // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated endpoints are at most seven and subsequent width-seven arithmetic normalizes them again.")]
                            7,
                        // #[gamma::skip(arith.rem_to_add, tag = "equivalent", reason = "Adding seven preserves the endpoint residue in the subsequent width-seven distance calculation.")]
                        end %
                            // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated endpoints are at most seven and subsequent width-seven arithmetic normalizes them again.")]
                            7,
                        6,
                    )
                }
            } else {
                (start, end, max)
            };
            let width = max - min + 1;
            let distance = (end + width - start) % width;
            let mut offset = 0;
            loop {
                let v = min + (start - min + offset) % width;
                if let Some(years) = &mut years {
                    let n = usize::from(v);
                    // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "A singleton year range inserts its only member at any positive stride.")]
                    years.insert_range(n, n, 1);
                } else {
                    let index = if field == CronField::DayOfWeek {
                        u16::from(weekday(
                            // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Only validated weekday values zero through seven reach this conversion.")]
                            u8::try_from(v).map_err(|_error| ParseError::OutOfRange)?,
                            dialect,
                        ))
                    } else {
                        v
                    };
                    compiled.bits |= 1 << index;
                }
                if step > distance - offset {
                    // #[gamma::skip(loop.break_to_continue, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                    break;
                }
                // #[gamma::skip(assign.add_to_mul, stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
                offset += step;
            }
        }
        assign_compiled(&mut self.schedule, field, compiled, days, years)?;
        Ok(self)
    }

    /// Inspect a field's numeric values, wildcards, and modifiers without changing them.
    #[must_use]
    pub const fn view(&self, field: CronField) -> FieldView<'_> {
        FieldView {
            schedule: &self.schedule,
            field,
        }
    }

    /// Finish the schedule and reject invalid day-field combinations.
    ///
    /// ```
    /// use chronoweave::cron::{CronField, Dialect, FieldValue, ScheduleBuilder};
    /// let schedule = ScheduleBuilder::new(Dialect::Vixie)
    ///     .field(CronField::Hour, &[FieldValue::Value(9)])?
    ///     .field(CronField::Minute, &[FieldValue::Value(0)])?
    ///     .build()?;
    /// assert_eq!(schedule.to_string(), "0 9 * * *");
    /// # Ok::<(), chronoweave::cron::ParseError>(())
    /// ```
    ///
    /// # Errors
    /// Rejects prohibited `?` use or incompatible day fields.
    pub fn build(&self) -> Result<Schedule, ParseError> {
        if !self.schedule.reboot {
            parser::validate_days(self.schedule.days, self.schedule.dialect)?;
        }
        Ok(self.schedule.clone())
    }
}

fn assign_compiled(
    schedule: &mut Schedule,
    field: CronField,
    compiled: Field,
    mut days: Days,
    years: Option<Years>,
) -> Result<(), ParseError> {
    match field {
        CronField::Second => {
            if schedule.dialect == Dialect::AwsEventBridge && compiled.bits != 1 {
                return Err(ParseError::OutOfRange);
            }
            schedule.second = compiled;
            if schedule.dialect != Dialect::AwsEventBridge {
                schedule.seconds = true;
            }
        }
        CronField::Minute => schedule.minute = compiled,
        CronField::Hour => schedule.hour = compiled,
        CronField::Month => schedule.month = compiled,
        CronField::DayOfMonth => {
            days.month = compiled;
            schedule.days = days;
        }
        CronField::DayOfWeek => {
            days.week = compiled;
            schedule.days = days;
        }
        CronField::Year => {
            schedule.years = years.expect("the year field compiles a year mask");
            schedule.years.wildcard = compiled.wildcard;
            if schedule.dialect != Dialect::AwsEventBridge {
                schedule.seconds = true;
            }
        }
    }
    Ok(())
}

fn value_range(
    value: FieldValue,
    dialect: Dialect,
    days: &mut Days,
    field: CronField,
    compiled: &mut Field,
    count: usize,
) -> Result<Option<(u16, u16, u16)>, ParseError> {
    let (min, max) = bounds(field, dialect);
    let range = match value {
        FieldValue::Any => {
            compiled.wildcard = true;
            (min, max, 1)
        }
        FieldValue::Every(step) => {
            compiled.wildcard = true;
            (min, max, step.get())
        }
        FieldValue::Value(value) => (value, value, 1),
        FieldValue::Range { start, end, step } => (start, end, step.get()),
        FieldValue::Unspecified
            if count == 1 && matches!(field, CronField::DayOfMonth | CronField::DayOfWeek) =>
        {
            if field == CronField::DayOfMonth {
                days.unspecified_month = true;
            } else {
                days.unspecified_week = true;
            }
            return Ok(None);
        }
        FieldValue::LastDay(offset) if field == CronField::DayOfMonth && offset <= 30 => {
            days.last_offsets |= 1 << offset;
            return Ok(None);
        }
        FieldValue::NearestWeekday(day)
            if field == CronField::DayOfMonth && (1..=31).contains(&day) =>
        {
            days.nearest |= 1 << day;
            return Ok(None);
        }
        FieldValue::LastWeekday if field == CronField::DayOfMonth => {
            days.last_weekday = true;
            return Ok(None);
        }
        FieldValue::LastInWeek(day)
            if field == CronField::DayOfWeek && (min..=max).contains(&u16::from(day)) =>
        {
            days.last_week |= 1 << weekday(day, dialect);
            return Ok(None);
        }
        FieldValue::NthWeekday { weekday: day, nth }
            if field == CronField::DayOfWeek
                && (min..=max).contains(&u16::from(day))
                && (1..=5).contains(&nth) =>
        {
            days.nth_week[usize::from(weekday(day, dialect))] |= 1 << (nth - 1);
            return Ok(None);
        }
        _ => return Err(ParseError::OutOfRange),
    };
    Ok(Some(range))
}

fn full(min: u8, max: u8) -> Field {
    Field {
        bits: ((1 << (max + 1)) - 1) & (u64::MAX << min),
        wildcard: true,
    }
}
fn weekday(v: u8, d: Dialect) -> u8 {
    if matches!(d, Dialect::Vixie | Dialect::Cronos) {
        v % 7
    } else {
        v - 1
    }
}
fn bounds(field: CronField, d: Dialect) -> (u16, u16) {
    match field {
        CronField::Second | CronField::Minute => (0, 59),
        CronField::Hour => (0, 23),
        CronField::DayOfMonth => (1, 31),
        CronField::Month => (1, 12),
        CronField::DayOfWeek => {
            if matches!(d, Dialect::Vixie | Dialect::Cronos) {
                (0, 7)
            } else {
                (1, 7)
            }
        }
        CronField::Year => {
            if d == Dialect::AwsEventBridge {
                (1970, 2199)
            } else {
                (1, crate::core::MAX_YEAR)
            }
        }
    }
}

/// Inspect the values of a cron builder field without changing them.
#[derive(Clone, Copy, Debug)]
pub struct FieldView<'a> {
    schedule: &'a Schedule,
    field: CronField,
}
impl<'a> FieldView<'a> {
    /// Iterate numeric values, with weekdays in the selected dialect's numbering.
    pub fn values(self) -> impl Iterator<Item = u16> + 'a {
        let (min, max) = bounds(self.field, self.schedule.dialect);
        (min..=max)
            .filter(move |v| match self.field {
                CronField::Year => self.schedule.years.contains(i32::from(*v)),
                CronField::DayOfWeek => {
                    *v != 7 || !matches!(self.schedule.dialect, Dialect::Vixie | Dialect::Cronos)
                }
                _ => true,
            })
            .filter(move |v| {
                if self.field == CronField::Year {
                    return true;
                }
                let field = self.numeric();
                let index = if self.field == CronField::DayOfWeek {
                    u16::from(weekday(
                        u8::try_from(*v).unwrap_or_default(),
                        self.schedule.dialect,
                    ))
                } else {
                    *v
                };
                field.bits & (1 << index) != 0
            })
    }
    /// Whether a literal or stepped wildcard occurs in this field.
    #[must_use]
    pub fn is_wildcard(self) -> bool {
        if self.field == CronField::Year {
            self.schedule.years.wildcard
        } else {
            self.numeric().wildcard
        }
    }
    /// Iterate nonnumeric day modifiers, including an unspecified field.
    pub fn modifiers(self) -> impl Iterator<Item = FieldValue> + 'a {
        let days = self.schedule.days;
        let shift = u8::from(!matches!(
            self.schedule.dialect,
            Dialect::Vixie | Dialect::Cronos
        ));
        let unspecified = (self.field == CronField::DayOfMonth && days.unspecified_month)
            || (self.field == CronField::DayOfWeek && days.unspecified_week);
        let first_day =
            // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "Validated nearest-weekday masks never select day zero.")]
            1;
        iter::once(FieldValue::Unspecified)
            .filter(move |_| unspecified)
            .chain(
                (0..=
                    // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated last-day offset masks contain no offset thirty-one.")]
                    30)
                    .filter(move |n| {
                        self.field == CronField::DayOfMonth && days.last_offsets & (1 << n) != 0
                    })
                    .map(FieldValue::LastDay),
            )
            .chain(
                (first_day..=31)
                    .filter(move |n| {
                        self.field == CronField::DayOfMonth && days.nearest & (1 << n) != 0
                    })
                    .map(FieldValue::NearestWeekday),
            )
            .chain(
                iter::once(FieldValue::LastWeekday)
                    .filter(move |_| self.field == CronField::DayOfMonth && days.last_weekday),
            )
            .chain(
                (
                    // #[gamma::skip(range.exclusive_to_inclusive, tag = "equivalent", reason = "Validated weekday masks contain only bits zero through six.")]
                    0..
                    // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated weekday masks contain only bits zero through six.")]
                    7
                )
                    .filter(move |w| {
                        self.field == CronField::DayOfWeek && days.last_week & (1 << w) != 0
                    })
                    .map(move |w| FieldValue::LastInWeek(w + shift)),
            )
            .chain((0..7).flat_map(move |w| {
                (1..=
                    // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated ordinal masks contain only ranks one through five.")]
                    5)
                    .filter(move |n| {
                        self.field == CronField::DayOfWeek
                            && days.nth_week[usize::from(w)] & (1 << (n - 1)) != 0
                    })
                    .map(move |nth| FieldValue::NthWeekday {
                        weekday: w + shift,
                        nth,
                    })
            }))
    }
    fn numeric(self) -> Field {
        match self.field {
            CronField::Second => self.schedule.second,
            CronField::Minute => self.schedule.minute,
            CronField::Hour => self.schedule.hour,
            CronField::Month => self.schedule.month,
            CronField::DayOfMonth => self.schedule.days.month,
            _ => self.schedule.days.week,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CronField, Dialect, Field, FieldValue, ScheduleBuilder, value_range};

    #[test]
    fn ordinary_compiled_ranges_have_a_positive_step_before_iteration() {
        for (field, value, expected) in [
            (CronField::Minute, FieldValue::Any, (0, 59, 1)),
            (CronField::DayOfMonth, FieldValue::Value(31), (31, 31, 1)),
        ] {
            let mut schedule = ScheduleBuilder::new(Dialect::Quartz).schedule;
            assert_eq!(
                value_range(
                    value,
                    schedule.dialect,
                    &mut schedule.days,
                    field,
                    &mut Field::default(),
                    1
                ),
                Ok(Some(expected))
            );
        }
    }
}

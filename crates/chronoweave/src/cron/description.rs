use super::{
    Dialect, Schedule,
    days::DayCombination,
    field::{Field, bit_values},
};
use ::core::fmt;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// An English description of a schedule's matching conditions.
///
/// The description states which fields must match, not the duration between runs.
/// It includes the day-combination rule and special day modifiers.
/// The formatter borrows the schedule and does not allocate.
#[derive(Clone, Copy, Debug)]
pub struct Description<'a> {
    schedule: &'a Schedule,
}

impl<'a> Description<'a> {
    pub(super) const fn new(schedule: &'a Schedule) -> Self {
        Self { schedule }
    }
}

fn separate(
    f: &mut fmt::Formatter<'_>,
    current: &mut Option<&'static str>,
    next: &'static str,
) -> fmt::Result {
    if let Some(text) = current {
        f.write_str(text)?;
    }
    *current = Some(next);
    Ok(())
}

fn values(
    f: &mut fmt::Formatter<'_>,
    field: Field,
    bounds: (u8, u8),
    singular: &str,
    plural: &str,
    names: &[&str],
) -> fmt::Result {
    let (min, max) = bounds;
    let full = ((1_u64 << (max + 1)) - 1) & (u64::MAX << min);
    if field.bits == full {
        return write!(f, "any {singular}");
    }
    write!(f, "{plural} ")?;
    let mut separator = None;
    for value in bit_values(field.bits) {
        separate(f, &mut separator, ", ")?;
        if names.is_empty() {
            write!(f, "{value}")?;
        } else {
            f.write_str(names[usize::try_from(value - u32::from(min)).unwrap_or_default()])?;
        }
    }
    Ok(())
}

impl Description<'_> {
    fn month_days(self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.schedule.days;
        if days.month.bits == 0xffff_fffe {
            return f.write_str("any day of the month");
        }
        let mut separator = None;
        for day in bit_values(days.month.bits) {
            separate(f, &mut separator, " or ")?;
            write!(f, "day {day} of the month")?;
        }
        for offset in bit_values(u64::from(days.last_offsets)) {
            separate(f, &mut separator, " or ")?;
            if offset == 0 {
                f.write_str("the last day of the month")?;
            } else {
                write!(f, "{offset} days before the last day of the month")?;
            }
        }
        if days.last_weekday {
            separate(f, &mut separator, " or ")?;
            f.write_str("the last Monday-to-Friday day of the month")?;
        }
        for day in bit_values(u64::from(days.nearest)) {
            separate(f, &mut separator, " or ")?;
            write!(
                f,
                "the nearest Monday-to-Friday day to existing day {day} in the same month"
            )?;
        }
        Ok(())
    }

    fn week_days(self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.schedule.days;
        if days.week.bits == 0x7f {
            return f.write_str("any day of the week");
        }
        let mut separator = None;
        for (index, name) in WEEKDAYS.iter().enumerate() {
            if days.week.bits & (1 << index) != 0 {
                separate(f, &mut separator, " or ")?;
                f.write_str(name)?;
            }
            if days.last_week & (1 << index) != 0 {
                separate(f, &mut separator, " or ")?;
                write!(f, "the last {name} of the month")?;
            }
            for (nth, ordinal) in ["first", "second", "third", "fourth", "fifth"]
                .iter()
                .enumerate()
            {
                if days.nth_week[index] & (1 << nth) != 0 {
                    separate(f, &mut separator, " or ")?;
                    write!(f, "the {ordinal} {name} of the month")?;
                }
            }
        }
        Ok(())
    }

    fn years(self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let schedule = self.schedule;
        if !schedule.years.explicit {
            return f.write_str(if schedule.dialect == Dialect::AwsEventBridge {
                "1970 through 2199"
            } else {
                "1 through 9999"
            });
        }
        let mut separator = None;
        let mut years = schedule
            .years
            .bits
            .iter()
            .enumerate()
            .flat_map(|(word, bits)| {
                bit_values(*bits)
                    .map(move |bit| word * 64 + usize::try_from(bit).unwrap_or_default())
            })
            .peekable();
        while let Some(start) = years.next() {
            let mut end = start;
            while let Some(next) = years.next_if(|next| *next == end + 1) {
                end = next;
            }
            separate(f, &mut separator, " or ")?;
            if start == end {
                write!(f, "{start}")?;
            } else {
                write!(f, "{start} through {end}")?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for Description<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let schedule = self.schedule;
        if schedule.reboot {
            return f.write_str("Run at startup. This schedule has no timed occurrences.");
        }
        f.write_str("Match ")?;
        values(f, schedule.second, (0, 59), "second", "seconds", &[])?;
        f.write_str(", ")?;
        values(f, schedule.minute, (0, 59), "minute", "minutes", &[])?;
        f.write_str(", and ")?;
        values(f, schedule.hour, (0, 23), "hour", "hours", &[])?;
        f.write_str(" in local time. Use ")?;
        values(f, schedule.month, (1, 12), "month", "months", &MONTHS)?;
        f.write_str(" in years ")?;
        self.years(f)?;
        f.write_str(". ")?;
        let days = schedule.days;
        if days.unspecified_month {
            f.write_str("Use this day rule: ")?;
            self.week_days(f)?;
        } else if days.unspecified_week {
            f.write_str("Use this day rule: ")?;
            self.month_days(f)?;
        } else {
            // Vixie uses OR when both day fields are restricted.
            let either = days.combination == DayCombination::Or
                && !days.month.wildcard
                && !days.week.wildcard;
            f.write_str(if either {
                "Use either day rule: ("
            } else {
                "Require both day rules: ("
            })?;
            self.month_days(f)?;
            f.write_str(if either { ") or (" } else { ") and (" })?;
            self.week_days(f)?;
            f.write_str(")")?;
        }
        f.write_str(". Apply the selected timezone policies to skipped or repeated local times.")
    }
}

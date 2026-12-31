use super::{
    Dialect, Label, Language, Schedule,
    days::DayCombination,
    field::{Field, bit_values},
};
use ::core::fmt;

/// A schedule description in the language supplied by the caller.
///
/// Formatting does not allocate.
pub struct LocalizedDescription<'a, L: Language + ?Sized> {
    schedule: &'a Schedule,
    language: &'a L,
}
impl<L: Language + ?Sized> fmt::Debug for LocalizedDescription<'_, L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalizedDescription")
            .field("schedule", &self.schedule)
            .finish_non_exhaustive()
    }
}
impl Schedule {
    /// Describe this schedule in the language supplied by the caller.
    ///
    /// The existing [`Self::describe`] English output is unchanged.
    ///
    /// Use the same schedule to display descriptions in two languages:
    ///
    /// ```
    /// use chronoweave::cron::{Dialect, English, Schedule, Spanish};
    ///
    /// let schedule = Schedule::parse("0 9 * * MON-FRI", Dialect::Vixie)?;
    /// println!("{}", schedule.describe_with(&English));
    /// println!("{}", schedule.describe_with(&Spanish));
    /// # Ok::<(), chronoweave::cron::ParseError>(())
    /// ```
    pub const fn describe_with<'a, L: Language + ?Sized>(
        &'a self,
        language: &'a L,
    ) -> LocalizedDescription<'a, L> {
        LocalizedDescription {
            schedule: self,
            language,
        }
    }
}
impl<L: Language + ?Sized> LocalizedDescription<'_, L> {
    fn field(
        &self,
        f: &mut fmt::Formatter<'_>,
        field: Field,
        min: u8,
        max: u8,
        months: bool,
    ) -> fmt::Result {
        let full = ((1_u64 << (max + 1)) - 1) & (u64::MAX << min);
        if field.bits == full {
            return f.write_str(self.language.text(Label::Any));
        }
        let mut separator = "";
        for n in bit_values(field.bits) {
            f.write_str(separator)?;
            if months {
                f.write_str(
                    self.language
                        .month(u8::try_from(n).expect("u64 bit positions fit in u8")),
                )?;
            } else {
                write!(f, "{n}")?;
            }
            separator = ",";
        }
        Ok(())
    }
    fn month_days(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.schedule.days;
        let mut first = days.month.bits == 0;
        if
        // #[gamma::skip(cond.always_true, tag = "equivalent", reason = "An empty numeric day mask writes nothing, so calling its formatter adds no output or failure.")]
        !first {
            self.field(f, days.month, 1, 31, false)?;
        }
        let mut join = |f: &mut fmt::Formatter<'_>| {
            if !first {
                write!(f, " {} ", self.language.text(Label::Or))?;
            }
            first = false;
            Ok::<_, fmt::Error>(())
        };
        for n in bit_values(u64::from(days.last_offsets)) {
            join(f)?;
            f.write_str(self.language.text(Label::LastDay))?;
            if n != 0 {
                write!(f, " - {n}")?;
            }
        }
        if days.last_weekday {
            join(f)?;
            f.write_str(self.language.text(Label::LastBusinessDay))?;
        }
        for n in bit_values(u64::from(days.nearest)) {
            join(f)?;
            write!(f, "{} {n}", self.language.text(Label::Nearest))?;
        }
        Ok(())
    }
    fn week_days(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.schedule.days;
        if days.week.bits == 0x7f {
            return f.write_str(self.language.text(Label::Any));
        }
        let mut first = true;
        let mut join = |f: &mut fmt::Formatter<'_>| {
            if !first {
                write!(f, " {} ", self.language.text(Label::Or))?;
            }
            first =
                // #[gamma::skip(assign_value.default, tag = "equivalent", reason = "The default bool value is false.")]
                false;
            Ok::<_, fmt::Error>(())
        };
        for w in 0..7 {
            let name = self.language.weekday(w);
            if days.week.bits & (1 << w) != 0 {
                join(f)?;
                f.write_str(name)?;
            }
            if days.last_week & (1 << w) != 0 {
                join(f)?;
                write!(f, "{} {name}", self.language.text(Label::Last))?;
            }
            for n in 1..=
                // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated ordinal masks contain only ranks one through five.")]
                5
            {
                if days.nth_week[usize::from(w)] & (1 << (n - 1)) != 0 {
                    join(f)?;
                    write!(
                        f,
                        "{} {n} {} {name}",
                        self.language.text(Label::Occurrence),
                        self.language.text(Label::Of)
                    )?;
                }
            }
        }
        Ok(())
    }
}
impl<L: Language + ?Sized> fmt::Display for LocalizedDescription<'_, L> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = self.schedule;
        let l = self.language;
        if s.is_reboot() {
            return f.write_str(l.text(Label::Startup));
        }
        f.write_str(l.text(Label::Match))?;
        for (field, label, max) in [
            (s.second, Label::Seconds, 59),
            (s.minute, Label::Minutes, 59),
            (s.hour, Label::Hours, 23),
        ] {
            write!(f, " {} (", l.text(label))?;
            self.field(f, field, 0, max, false)?;
            f.write_str(")")?;
        }
        write!(f, "; {} (", l.text(Label::Months))?;
        self.field(f, s.month, 1, 12, true)?;
        write!(f, "); {} (", l.text(Label::Years))?;
        if s.years.explicit {
            let mut separator = "";
            let first_year =
                // #[gamma::skip(literal.int_decrement, tag = "equivalent", reason = "Validated year masks never contain year zero.")]
                1;
            for year in (first_year..=
                // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Validated year masks never contain year ten thousand.")]
                9999)
                .filter(|y| s.years.contains(*y))
            {
                write!(f, "{separator}{year}")?;
                separator = ",";
            }
        } else {
            f.write_str(if s.dialect == Dialect::AwsEventBridge {
                "1970-2199"
            } else {
                l.text(Label::Any)
            })?;
        }
        write!(f, "); {}: ", l.text(Label::Days))?;
        if s.days.unspecified_month {
            self.week_days(f)?;
        } else if s.days.unspecified_week {
            self.month_days(f)?;
        } else {
            f.write_str("(")?;
            self.month_days(f)?;
            let either = s.days.combination == DayCombination::Or
                && !s.days.month.wildcard
                && !s.days.week.wildcard;
            write!(
                f,
                ") {} (",
                l.text(if either { Label::Or } else { Label::And })
            )?;
            self.week_days(f)?;
            f.write_str(")")?;
        }
        Ok(())
    }
}

use super::rule::{COUNT, FREQ, INTERVAL, UNTIL, WKST};
use super::{Rule, Start, TimeDomain, Until, rule_builder::RuleField};
use crate::core::CivilDateTime;
use ::core::fmt::{self, Write};
use ::core::str;

pub(super) fn write_date(w: &mut impl Write, start: Start) -> fmt::Result {
    fn pair(n: u8) -> [u8; 2] {
        [b'0' + n / 10, b'0' + n % 10]
    }

    let d = start.local;
    let mut text = *b"00000000T000000Z";
    text[..2].copy_from_slice(&pair(u8::try_from(d.year() / 100).expect("year <= 9999")));
    text[2..4].copy_from_slice(&pair(u8::try_from(d.year() % 100).expect("two digits")));
    text[4..6].copy_from_slice(&pair(d.month()));
    text[6..8].copy_from_slice(&pair(d.day()));
    let len = if start.domain == TimeDomain::Date {
        8
    } else {
        text[9..11].copy_from_slice(&pair(d.hour()));
        text[11..13].copy_from_slice(&pair(d.minute()));
        text[13..15].copy_from_slice(&pair(d.second()));
        if start.domain == TimeDomain::Utc {
            16
        } else {
            15
        }
    };
    w.write_str(str::from_utf8(&text[..len]).expect("ASCII calendar fields"))
}
const DAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.frequency {
            super::Frequency::Secondly => "FREQ=SECONDLY",
            super::Frequency::Minutely => "FREQ=MINUTELY",
            super::Frequency::Hourly => "FREQ=HOURLY",
            super::Frequency::Daily => "FREQ=DAILY",
            super::Frequency::Weekly => "FREQ=WEEKLY",
            super::Frequency::Monthly => "FREQ=MONTHLY",
            super::Frequency::Yearly => "FREQ=YEARLY",
        })?;
        if self.present & INTERVAL != 0 {
            write!(f, ";INTERVAL={}", self.interval)?;
        }
        if let Some(n) = self.count {
            write!(f, ";COUNT={n}")?;
        }
        if let Some(until) = self.until {
            f.write_str(";UNTIL=")?;
            let start = match until {
                Until::Utc(t) => Start::new(
                    // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Parsing and typed construction already validate the UTC UNTIL civil range.")]
                    CivilDateTime::from_unix_seconds(t.0).map_err(|_error| fmt::Error)?,
                    TimeDomain::Utc,
                ),
                Until::Local(d) => Start::new(d, TimeDomain::Floating),
                Until::Date(d) => {
                    let time =
                        // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "DATE formatting ignores all clock components.")]
                        0;
                    Start::new(
                        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The stored CivilDate and zero clock components are validated.")]
                        CivilDateTime::from_date(d, time, time, time).map_err(|_err| fmt::Error)?,
                        TimeDomain::Date,
                    )
                }
            };
            write_date(f, start)?;
        }
        // #[gamma::skip(bitwise.and_to_or, bitwise.and_to_xor, bitwise.or_to_and, cond.always_false, literal.int_increment, unary.remove_not, tag = "equivalent", reason = "The full formatter individually guards every remaining field; these changes only disable early return.")]
        if self.present & !(FREQ | INTERVAL | COUNT | UNTIL) == 0 {
            return Ok(());
        }
        for (field, name) in [
            (RuleField::Second, "BYSECOND"),
            (RuleField::Minute, "BYMINUTE"),
            (RuleField::Hour, "BYHOUR"),
            (RuleField::MonthDay, "BYMONTHDAY"),
            (RuleField::YearDay, "BYYEARDAY"),
            (RuleField::WeekNumber, "BYWEEKNO"),
            (RuleField::Month, "BYMONTH"),
            (RuleField::SetPosition, "BYSETPOS"),
        ] {
            if !self.has(field.bit()) {
                continue;
            }
            write!(f, ";{name}=")?;
            let mut separator = "";
            for n in self.values(field) {
                write!(f, "{separator}{n}")?;
                separator = ",";
            }
        }
        if self.has(super::rule::DAY) {
            f.write_str(";BYDAY=")?;
            let mut separator = "";
            for day in self.by_days() {
                f.write_str(separator)?;
                if let Some(n) = day.ordinal {
                    write!(f, "{n}")?;
                }
                f.write_str(DAYS[day.weekday as usize])?;
                separator = ",";
            }
        }
        if self.present & WKST != 0 {
            write!(f, ";WKST={}", DAYS[self.week_start() as usize])?;
        }
        Ok(())
    }
}

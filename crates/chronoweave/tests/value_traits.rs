//! Downstream value-key and canonical-error interoperability.
use chronoweave::core::{
    CivilDateTime, FixedOffset, FoldPolicy, GapPolicy, LocalResolution, Policies, Timestamp,
};
#[cfg(feature = "cron")]
use std::hash::{DefaultHasher, Hash, Hasher};
use std::{collections::HashSet, fmt};

#[derive(Clone, Eq, Hash, PartialEq)]
struct PolicyKey(
    LocalResolution,
    GapPolicy,
    FoldPolicy,
    Policies,
    FixedOffset,
);

#[cfg(feature = "cron")]
fn hash(value: &impl Hash) -> u64 {
    let mut state = DefaultHasher::new();
    value.hash(&mut state);
    state.finish()
}

#[test]
fn downstream_policy_keys_hash_consistently_with_equality() {
    let instant = Timestamp(
        CivilDateTime::new(2024, 1, 1, 0, 0, 0)
            .expect("date")
            .unix_seconds(),
    );
    for resolution in [
        LocalResolution::Unique(instant),
        LocalResolution::Gap {
            before: instant,
            after: instant.checked_add(1).expect("next second"),
        },
        LocalResolution::Fold {
            earlier: instant,
            later: instant.checked_add(3600).expect("later fold"),
        },
    ] {
        for gap in [
            GapPolicy::Skip,
            GapPolicy::ClampForward,
            GapPolicy::ShiftForward,
        ] {
            for fold in [FoldPolicy::Earlier, FoldPolicy::Later, FoldPolicy::Both] {
                let key = PolicyKey(
                    resolution,
                    gap,
                    fold,
                    Policies { gap, fold },
                    FixedOffset::new(7200).expect("offset"),
                );
                let equivalent = key.clone();
                let mut keys = HashSet::new();
                assert!(keys.insert(key));
                assert!(keys.contains(&equivalent));
            }
        }
    }
}

#[cfg(feature = "cron")]
#[test]
fn downstream_schedule_keys_preserve_equal_schedule_hashes() {
    use chronoweave::cron::{Dialect, Schedule};
    #[derive(Clone, Eq, Hash, PartialEq)]
    struct Key(Dialect, Schedule);
    for (dialect, text) in [
        (Dialect::Vixie, "0 30 2 * * FRI"),
        (Dialect::Quartz, "0 30 2 ? * FRI"),
        (Dialect::AwsEventBridge, "30 2 ? * FRI 2024"),
    ] {
        let schedule = Schedule::parse(text, dialect).expect("schedule");
        let copy = Schedule::parse(schedule.to_string(), dialect).expect("normalized schedule");
        assert_eq!(schedule, copy);
        assert_eq!(hash(&Key(dialect, schedule)), hash(&Key(dialect, copy)));
    }
}

#[cfg(feature = "rrule")]
#[test]
fn downstream_recurrence_keys_and_canonical_error_conversion() {
    use chronoweave::{
        core::{CivilDate, ResolveError, TimeZoneResolver, Utc},
        rrule::{Error, Frequency, Occurrence, Start, TimeDomain, Until},
    };
    #[derive(Clone, Eq, Hash, PartialEq)]
    struct Key(Frequency, Until, TimeDomain, Start, Occurrence);
    fn resolve(zone: &impl TimeZoneResolver, instant: Timestamp) -> Result<CivilDateTime, Error> {
        Ok(zone.local_at(instant)?)
    }
    let local = CivilDateTime::new(2024, 1, 1, 10, 0, 0).expect("date");
    for frequency in [
        Frequency::Secondly,
        Frequency::Minutely,
        Frequency::Hourly,
        Frequency::Daily,
        Frequency::Weekly,
        Frequency::Monthly,
        Frequency::Yearly,
    ] {
        for until in [
            Until::Utc(Timestamp(local.unix_seconds())),
            Until::Local(local),
            Until::Date(CivilDate::new(2024, 1, 1).expect("date")),
        ] {
            for domain in [
                TimeDomain::Utc,
                TimeDomain::Floating,
                TimeDomain::Zoned,
                TimeDomain::Date,
            ] {
                let key = Key(
                    frequency,
                    until,
                    domain,
                    Start::new(local, domain),
                    Occurrence {
                        local,
                        instant: Timestamp(local.unix_seconds()),
                    },
                );
                let equivalent = key.clone();
                let mut keys = HashSet::new();
                assert!(keys.insert(key));
                assert!(keys.contains(&equivalent));
            }
        }
    }
    assert_eq!(
        resolve(&Utc, Timestamp(i64::MAX)),
        Err(Error::TimeZone(ResolveError::OutOfRange))
    );
    for error in [ResolveError::OutOfRange, ResolveError::InvalidResolution] {
        assert_eq!(Error::from(error), Error::TimeZone(error));
    }
}

fn assert_diagnostic_write_failures(arguments: fmt::Arguments<'_>) {
    struct Sink {
        writes: usize,
        fail: usize,
    }
    impl fmt::Write for Sink {
        fn write_str(&mut self, _: &str) -> fmt::Result {
            let write = self.writes;
            self.writes += 1;
            if write == self.fail {
                Err(fmt::Error)
            } else {
                Ok(())
            }
        }
    }
    let mut complete = Sink {
        writes: 0,
        fail: usize::MAX,
    };
    fmt::write(&mut complete, arguments).expect("complete diagnostic");
    assert!(complete.writes > 0);
    for fail in 0..complete.writes {
        let mut sink = Sink { writes: 0, fail };
        assert!(fmt::write(&mut sink, arguments).is_err(), "write {fail}");
    }
}

#[test]
fn manual_diagnostics_propagate_a_failed_write_at_every_prefix() {
    use chronoweave::core::ParseField;
    for (field, text) in [
        (ParseField::Expression, "expression"),
        (ParseField::CronSecond, "seconds"),
        (ParseField::CronMinute, "minutes"),
        (ParseField::CronHour, "hours"),
        (ParseField::CronDayOfMonth, "day of month"),
        (ParseField::CronMonth, "month"),
        (ParseField::CronDayOfWeek, "day of week"),
        (ParseField::CronYear, "year"),
        (ParseField::Frequency, "FREQ"),
        (ParseField::Interval, "INTERVAL"),
        (ParseField::Count, "COUNT"),
        (ParseField::Until, "UNTIL"),
        (ParseField::BySecond, "BYSECOND"),
        (ParseField::ByMinute, "BYMINUTE"),
        (ParseField::ByHour, "BYHOUR"),
        (ParseField::ByDay, "BYDAY"),
        (ParseField::ByMonthDay, "BYMONTHDAY"),
        (ParseField::ByYearDay, "BYYEARDAY"),
        (ParseField::ByWeekNumber, "BYWEEKNO"),
        (ParseField::ByMonth, "BYMONTH"),
        (ParseField::BySetPosition, "BYSETPOS"),
        (ParseField::WeekStart, "WKST"),
        (ParseField::DtStart, "DTSTART"),
        (ParseField::Rdate, "RDATE"),
        (ParseField::Exdate, "EXDATE"),
        (ParseField::TimeZone, "TZID"),
        (ParseField::Property, "property"),
    ] {
        assert_eq!(field.to_string(), text);
        assert_diagnostic_write_failures(format_args!("{field}"));
    }
    #[cfg(feature = "cron")]
    assert_cron_diagnostics();
    #[cfg(feature = "rrule")]
    {
        use chronoweave::{
            core::{ResolveError, Utc},
            rrule::{Error, RecurrenceSet, WorkBudget},
        };
        for error in [
            Error::InvalidRule,
            Error::Unsupported,
            Error::LeapSecond,
            Error::InvalidCombination,
            Error::DomainMismatch,
            Error::Capacity,
            Error::WorkLimit,
            Error::TimeZone(ResolveError::OutOfRange),
            Error::TimeZone(ResolveError::InvalidResolution),
        ] {
            assert_diagnostic_write_failures(format_args!("{error}"));
            let located = Error::At {
                kind: error.kind(),
                field: ParseField::Property,
                offset: 3,
            };
            assert_diagnostic_write_failures(format_args!("{located}"));
            assert_eq!(located.without_location(), error);
        }

        let budget = WorkBudget::new(32);
        assert_diagnostic_write_failures(format_args!("{budget:?}"));
        let set = RecurrenceSet::<0, 1>::parse("DTSTART:20240101T000000Z", None).expect("set");
        let window = set.between(.., 1, &Utc).expect("window");
        assert_diagnostic_write_failures(format_args!("{window:?}"));
        #[cfg(feature = "alloc")]
        {
            use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
            let set = AllocRecurrenceSet::parse(
                "DTSTART:20240101T000000Z\nRDATE:20240102T000000Z",
                None,
                SetLimits { rules: 0, dates: 1 },
            )
            .expect("runtime set");
            assert_diagnostic_write_failures(format_args!("{set:?}"));
        }
    }
}

#[cfg(feature = "cron")]
fn assert_cron_diagnostics() {
    use chronoweave::{
        core::Utc,
        cron::{Dialect, English, ParseError, Schedule},
    };
    let error = Schedule::parse("bad * * * *", Dialect::Vixie).expect_err("bad field");
    for error in [
        error,
        ParseError::FieldCount,
        ParseError::Syntax,
        ParseError::OutOfRange,
        ParseError::DayRule,
        ParseError::Macro,
        ParseError::MissingSeed,
        ParseError::Unsupported,
        ParseError::InputTooLong,
    ] {
        assert_diagnostic_write_failures(format_args!("{error}"));
        assert_diagnostic_write_failures(format_args!("{}", error.without_location()));
    }
    let schedule = Schedule::parse("@daily", Dialect::Vixie).expect("schedule");
    let window = schedule.between(.., 1, &Utc, Policies::default());
    assert_diagnostic_write_failures(format_args!("{window:?}"));
    for text in [
        "@reboot",
        "* * * * * *",
        "0,59 0,59 0,23 1,31 1,12 0,6 1,9999",
        "0 0 0 L,L-30,LW,1W,31W * ?",
        "0 0 0 ? * 1,7,1L,7L,1#1,7#5",
    ] {
        let dialect = if text.contains('#') || text.contains('L') {
            Dialect::Quartz
        } else {
            Dialect::Vixie
        };
        let schedule = Schedule::parse(text, dialect).expect("description schedule");
        assert_diagnostic_write_failures(format_args!("{schedule}"));
        assert_diagnostic_write_failures(format_args!("{}", schedule.describe_with(&English)));
    }
    for (text, dialect) in [
        ("0 0 0 1 1 * */9999", Dialect::Vixie),
        ("0 0 0 1 1 * */9999,2", Dialect::Vixie),
        ("0 0 ? * MON */9999", Dialect::AwsEventBridge),
    ] {
        let schedule = Schedule::parse(text, dialect).expect("year schedule");
        assert_diagnostic_write_failures(format_args!("{schedule}"));
    }
    let description = schedule.describe_with(&English);
    assert_eq!(
        format!("{description:?}"),
        format!("LocalizedDescription {{ schedule: {schedule:?}, .. }}")
    );
    assert_diagnostic_write_failures(format_args!("{description:?}"));
    let mut reverse = schedule.reverse_cursor(Timestamp(1), &Utc, Policies::default());
    assert_eq!(
        format!("{reverse:?}"),
        "ReverseCursor { before: Timestamp(1), done: false, .. }"
    );
    assert_diagnostic_write_failures(format_args!("{reverse:?}"));
    assert_eq!(reverse.next(), Some(Ok(Timestamp(0))));
    assert_eq!(
        format!("{reverse:?}"),
        "ReverseCursor { before: Timestamp(0), done: false, .. }"
    );
}

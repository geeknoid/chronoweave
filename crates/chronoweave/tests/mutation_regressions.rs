//! Boundary and work-contract regressions.

#[cfg(feature = "cron")]
mod cron {
    use chronoweave::{
        core::{
            CivilDateTime, LocalResolution, Policies, ResolveError, TimeZoneResolver, Timestamp,
            Utc,
        },
        cron::{CronField, Dialect, FieldValue, ParseError, Schedule, ScheduleBuilder},
    };

    #[test]
    fn explicit_year_wildcards_and_first_weekday_ordinals_keep_their_canonical_text() {
        for text in ["0 0 0 ? * * */1", "0 0 0 ? * 2#1"] {
            assert_eq!(
                Schedule::parse(text, Dialect::Quartz)
                    .expect("schedule")
                    .to_string(),
                text
            );
        }
        assert_eq!(
            Schedule::parse_seeded("0 0 H(29-31) * *", Dialect::Cronos, b"job")
                .expect_err("hash domain")
                .without_location(),
            ParseError::OutOfRange
        );
        let mut builder = ScheduleBuilder::new(Dialect::Vixie);
        builder
            .field(CronField::Year, &[FieldValue::Value(2024)])
            .expect("year");
        assert!(!builder.view(CronField::Year).is_wildcard());
    }

    fn clock(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> CivilDateTime {
        CivilDateTime::new(year, month, day, hour, minute, second).expect("clock")
    }

    #[test]
    fn typed_wrapped_months_and_full_weekday_alias_ranges_match_text_compilation() {
        use std::num::NonZeroU16;
        for (dialect, field, start, end, text) in [
            (
                Dialect::Quartz,
                CronField::Month,
                11,
                2,
                "0 * * * 1,2,11,12 ?",
            ),
            (
                Dialect::Cronos,
                CronField::DayOfWeek,
                0,
                7,
                "* * * * 0,1,2,3,4,5,6",
            ),
        ] {
            let mut builder = ScheduleBuilder::new(dialect);
            builder
                .field(
                    field,
                    &[FieldValue::Range {
                        start,
                        end,
                        step: NonZeroU16::new(1).expect("step"),
                    }],
                )
                .expect("range");
            assert_eq!(
                builder.build().expect("build"),
                Schedule::parse(text, dialect).expect("text"),
                "{dialect:?}"
            );
        }
    }

    #[test]
    fn explicit_reverse_years_can_precede_the_four_hundred_year_search_cycle() {
        let schedule = Schedule::parse("0 0 0 1 JAN * 1000", Dialect::Vixie).expect("schedule");
        assert_eq!(
            schedule.previous_matching(clock(2024, 1, 1, 0, 0, 0)),
            Some(clock(1000, 1, 1, 0, 0, 0))
        );
        let first = Schedule::parse("0 0 0 1 JAN * 1", Dialect::Vixie).expect("first year");
        assert_eq!(
            first.previous_matching(clock(1, 1, 1, 0, 0, 0)),
            Some(clock(1, 1, 1, 0, 0, 0))
        );
        let absent = Schedule::parse("0 0 0 31 JAN * 1", Dialect::Vixie).expect("later day");
        assert_eq!(absent.previous_matching(clock(1, 1, 1, 0, 0, 0)), None);
    }

    #[test]
    fn certified_bounds_do_not_hide_resolver_errors_at_equal_search_cutoffs() {
        struct FailAt {
            offset: i32,
            failed: i64,
        }
        impl TimeZoneResolver for FailAt {
            fn offset_bounds(&self) -> (i32, i32) {
                (0, 3600)
            }
            fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
                CivilDateTime::from_unix_seconds(instant.0 + i64::from(self.offset))
                    .map_err(|_error| ResolveError::OutOfRange)
            }
            fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
                if local.unix_seconds() == self.failed {
                    Err(ResolveError::OutOfRange)
                } else {
                    Ok(LocalResolution::Unique(Timestamp(
                        local.unix_seconds() - i64::from(self.offset),
                    )))
                }
            }
        }
        let schedule = Schedule::parse("0 1,2 * * *", Dialect::Vixie).expect("schedule");
        let first = clock(2024, 1, 1, 1, 0, 0).unix_seconds();
        let forward = FailAt {
            offset: 0,
            failed: first + 3600,
        };
        assert_eq!(
            schedule.next_after(Timestamp(first - 1), &forward, Policies::default()),
            Err(ResolveError::OutOfRange)
        );
        let reverse = FailAt {
            offset: 3600,
            failed: first,
        };
        assert_eq!(
            schedule.previous_before(Timestamp(first + 1), &reverse, Policies::default()),
            Err(ResolveError::OutOfRange)
        );
    }

    #[test]
    fn reverse_hints_exclude_a_fold_instant_equal_to_the_query_boundary() {
        use std::cell::Cell;
        struct Fold(i64, Cell<usize>);
        impl TimeZoneResolver for Fold {
            fn offset_bounds(&self) -> (i32, i32) {
                (0, 3600)
            }
            fn offset_bounds_between(
                &self,
                start: Timestamp,
                end: Timestamp,
            ) -> Result<(i32, i32), ResolveError> {
                Ok(if end.0 < self.0 {
                    (3600, 3600)
                } else if start.0 >= self.0 {
                    (0, 0)
                } else {
                    (0, 3600)
                })
            }
            fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
                CivilDateTime::from_unix_seconds(
                    instant.0 + if instant.0 < self.0 { 3600 } else { 0 },
                )
                .map_err(|_error| ResolveError::OutOfRange)
            }
            fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
                self.1.set(self.1.get() + 1);
                let wall = local.unix_seconds();
                Ok(if wall < self.0 {
                    LocalResolution::Unique(Timestamp(wall - 3600))
                } else if wall < self.0 + 3600 {
                    LocalResolution::Fold {
                        earlier: Timestamp(wall - 3600),
                        later: Timestamp(wall),
                    }
                } else {
                    LocalResolution::Unique(Timestamp(wall))
                })
            }
        }
        use chronoweave::core::FoldPolicy;
        let boundary = clock(2024, 1, 1, 1, 0, 0).unix_seconds();
        let schedule = Schedule::parse("0 1 * * *", Dialect::Vixie).expect("schedule");
        let policies = Policies {
            fold: FoldPolicy::Both,
            ..Policies::default()
        };
        assert_eq!(
            schedule.previous_before(Timestamp(boundary), &Fold(boundary, Cell::new(0)), policies),
            Ok(Some(Timestamp(boundary - 3600)))
        );
        let schedule = Schedule::parse("1 0 1,2 * * *", Dialect::Vixie).expect("second precision");
        let zone = Fold(boundary, Cell::new(0));
        assert_eq!(
            schedule.previous_before(Timestamp(boundary + 2), &zone, policies),
            Ok(Some(Timestamp(boundary + 1)))
        );
        assert_eq!(
            zone.1.get(),
            2,
            "a certified constant-offset interval needs only its hint and winning resolution"
        );
    }

    #[test]
    fn reverse_minute_carries_preserve_the_immediately_preceding_selected_minute() {
        let schedule = Schedule::parse("40 12,13 3 * * *", Dialect::Vixie).expect("schedule");
        assert_eq!(
            schedule.previous_matching(clock(2024, 1, 2, 3, 13, 5)),
            Some(clock(2024, 1, 2, 3, 12, 40))
        );
    }

    #[test]
    fn exhausted_reverse_cursors_report_fusion_in_their_debug_state() {
        let schedule = Schedule::parse("@reboot", Dialect::Vixie).expect("startup");
        let mut cursor = schedule.reverse_cursor(Timestamp(0), &Utc, Policies::default());
        assert_eq!(cursor.next(), None);
        assert_eq!(
            format!("{cursor:?}"),
            "ReverseCursor { before: Timestamp(0), done: true, .. }"
        );
        assert_eq!(cursor.next(), None);
    }

    #[test]
    fn included_forward_bounds_do_not_resolve_an_extra_historical_second() {
        struct FailBefore(Timestamp);
        impl TimeZoneResolver for FailBefore {
            fn offset_bounds(&self) -> (i32, i32) {
                (0, 0)
            }
            fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
                Utc.local_at(instant)
            }
            fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
                if local.unix_seconds() < self.0.0 {
                    Err(ResolveError::OutOfRange)
                } else {
                    Utc.resolve(local)
                }
            }
        }
        let lower = Timestamp(clock(2024, 1, 1, 0, 0, 0).unix_seconds());
        let zone = FailBefore(lower);
        let schedule = Schedule::parse("* * * * * *", Dialect::Vixie).expect("schedule");
        let mut window = schedule.between(lower.., 1, &zone, Policies::default());
        assert_eq!(window.next(), Some(Ok(lower)));
        assert_eq!(window.next(), None);
    }
}

#[cfg(feature = "rrule")]
mod rrule {
    use chronoweave::{
        core::{CivilDateTime, ParseField, Utc},
        rrule::{Error, RecurrenceSet, Rule, Start, TimeDomain, WorkBudget},
    };

    fn start() -> Start {
        Start::new(
            CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start"),
            TimeDomain::Utc,
        )
    }

    #[test]
    fn fixed_offset_budget_errors_propagate_after_local_candidate_preparation() {
        let rule = Rule::parse("FREQ=SECONDLY;COUNT=2").expect("rule");
        for limit in 0..=20 {
            let budget = WorkBudget::new(limit);
            let mut cursor = rule
                .cursor_with_work_budget(start(), &Utc, &budget)
                .expect("cursor");
            let mut count = 0;
            for result in cursor.by_ref() {
                match result {
                    Ok(value) => {
                        assert_eq!(value.instant.0, start().local.unix_seconds() + count);
                        count += 1;
                    }
                    Err(error) => {
                        assert_eq!(error, Error::WorkLimit);
                        break;
                    }
                }
            }
            assert_eq!(cursor.next(), None);
        }
    }

    #[test]
    fn maximum_count_remains_exhausted_after_the_u32_rank_limit() {
        use chronoweave::core::Timestamp;
        let rule = Rule::parse("FREQ=SECONDLY;COUNT=4294967295").expect("maximum count");
        let after = Timestamp(start().local.unix_seconds() + i64::from(u32::MAX) + 10);
        assert_eq!(rule.next_after(start(), after, &Utc).expect("query"), None);
    }

    #[test]
    fn set_windows_stop_at_the_requested_limit_even_when_more_values_exist() {
        let input = "DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=5";
        let fixed = RecurrenceSet::<1, 0>::parse(input, None).expect("set");
        for limit in [0, 1, 2, 3] {
            let mut window = fixed.between(.., limit, &Utc).expect("window");
            assert_eq!(
                window
                    .by_ref()
                    .collect::<Result<Vec<_>, _>>()
                    .expect("values")
                    .len(),
                limit
            );
            assert_eq!(window.next(), None);
            let budget = WorkBudget::new(1000);
            assert_eq!(
                fixed
                    .between_with_work_budget(.., limit, &Utc, &budget)
                    .expect("window")
                    .collect::<Result<Vec<_>, _>>()
                    .expect("values")
                    .len(),
                limit
            );
            #[cfg(feature = "alloc")]
            {
                use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
                let dynamic =
                    AllocRecurrenceSet::parse(input, None, SetLimits { rules: 1, dates: 0 })
                        .expect("dynamic");
                let budget = WorkBudget::new(1000);
                assert_eq!(
                    dynamic
                        .between_with_work_budget(.., limit, &Utc, &budget)
                        .expect("window")
                        .collect::<Result<Vec<_>, _>>()
                        .expect("values")
                        .len(),
                    limit
                );
            }
        }
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn runtime_budget_queries_validate_domains_before_constructing_a_window() {
        use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
        let mut set =
            AllocRecurrenceSet::new(start(), SetLimits { rules: 1, dates: 0 }).expect("set");
        set.add_rule(Rule::parse("FREQ=DAILY;UNTIL=20240102").expect("date until"))
            .expect("rule");
        let budget = WorkBudget::new(1000);
        assert_eq!(
            set.between_with_work_budget(.., 1, &Utc, &budget)
                .expect_err("domain mismatch"),
            Error::DomainMismatch
        );
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn runtime_zoned_additions_require_a_label_even_with_a_utc_start() {
        use chronoweave::rrule::{AllocRecurrenceSet, SetLimits};
        let mut set =
            AllocRecurrenceSet::new(start(), SetLimits { rules: 0, dates: 1 }).expect("set");
        set.add_rdate_value(Start::new(start().local, TimeDomain::Zoned))
            .expect("addition");
        assert_eq!(
            set.format(None).expect_err("label required"),
            Error::DomainMismatch
        );
        assert!(
            set.format(Some("X"))
                .expect("label")
                .to_string()
                .contains("RDATE;TZID=X:")
        );
    }

    #[test]
    fn invalid_external_labels_report_the_beginning_of_the_label_context() {
        let input = "DTSTART:20240101T000000Z";
        for label in ["", "A\nB", "A\"B"] {
            let error =
                RecurrenceSet::<0, 0>::parse(input, Some(label)).expect_err("invalid label");
            let location = error.location().expect("location");
            assert_eq!(location.field, ParseField::TimeZone);
            assert_eq!(location.offset, 0);
        }
        let rule = Rule::parse("FREQ=DAILY").expect("rule");
        assert_eq!(
            rule.between(start(), .., 0, &Utc)
                .expect("empty window")
                .next(),
            None
        );
    }
}

#[cfg(feature = "periods")]
mod periods {
    use chronoweave::{
        core::{
            CivilDateTime, LocalResolution, ParseField, ResolveError, TimeZoneResolver, Timestamp,
            Utc,
        },
        rrule::{Duration, Error, ErrorKind, Period, PeriodSet, Start, TimeDomain},
    };
    use std::cell::Cell;

    struct ForwardStep {
        transition: Timestamp,
        calls: Cell<usize>,
    }
    impl TimeZoneResolver for ForwardStep {
        fn offset_bounds(&self) -> (i32, i32) {
            (0, 3600)
        }
        fn local_at(&self, instant: Timestamp) -> Result<CivilDateTime, ResolveError> {
            Utc.local_at(Timestamp(
                instant.0 + if instant >= self.transition { 3600 } else { 0 },
            ))
        }
        fn resolve(&self, local: CivilDateTime) -> Result<LocalResolution, ResolveError> {
            self.calls.set(self.calls.get() + 1);
            let wall = local.unix_seconds();
            Ok(
                if wall >= self.transition.0 && wall < self.transition.0 + 3600 {
                    LocalResolution::Gap {
                        before: Timestamp(self.transition.0 - 1),
                        after: self.transition,
                    }
                } else {
                    LocalResolution::Unique(Timestamp(
                        wall - if wall >= self.transition.0 + 3600 {
                            3600
                        } else {
                            0
                        },
                    ))
                },
            )
        }
    }

    #[test]
    fn distinct_period_clocks_cannot_collapse_to_the_same_resolved_instant() {
        let clock = |hour| CivilDateTime::new(2024, 1, 2, hour, 30, 0).expect("clock");
        let zone = ForwardStep {
            transition: Timestamp(clock(2).unix_seconds() - 1800),
            calls: Cell::new(0),
        };
        let period = Period::ending_at(
            Start::new(clock(2), TimeDomain::Zoned),
            Start::new(clock(3), TimeDomain::Zoned),
        )
        .expect("distinct clocks");
        assert_eq!(period.resolve(&zone), Err(Error::InvalidRule));
    }

    #[test]
    fn elapsed_only_periods_resolve_the_start_once_without_replaying_nominal_days() {
        let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start");
        let zone = ForwardStep {
            transition: Timestamp(local.unix_seconds() + 86400),
            calls: Cell::new(0),
        };
        let period = Period::lasting(
            Start::new(local, TimeDomain::Floating),
            Duration::new(0, 1).expect("second"),
        )
        .expect("period");
        assert_eq!(
            period.resolve(&zone),
            Ok((
                Timestamp(local.unix_seconds()),
                Timestamp(local.unix_seconds() + 1)
            ))
        );
        assert_eq!(zone.calls.get(), 1);
    }

    #[test]
    fn period_value_tags_reject_unknown_types_and_non_rdate_properties() {
        let prefix = "DTSTART:20240101T000000Z\n";
        let value = "20240102T000000Z/PT1H";
        assert_eq!(
            PeriodSet::<0, 1>::parse(format!("{prefix}RDATE;VALUE=BOGUS:{value}"), None)
                .expect_err("unknown value type")
                .without_location(),
            Error::Unsupported
        );
        assert_eq!(
            PeriodSet::<0, 1>::parse(format!("{prefix}EXDATE;VALUE=PERIOD:{value}"), None)
                .expect_err("periods are additions only"),
            Error::At {
                kind: ErrorKind::Unsupported,
                field: ParseField::Exdate,
                offset: prefix.len()
            }
        );
    }
}

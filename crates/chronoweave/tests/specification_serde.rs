//! Validated serialization without exposing resolver or cursor execution state.
#![cfg(feature = "serde")]
use chronoweave::core::{CivilDate, CivilDateTime};
#[cfg(any(feature = "cron", feature = "rrule"))]
use chronoweave::core::{FoldPolicy, GapPolicy, Policies};
use serde::{Serialize, de::DeserializeOwned};
#[cfg(any(feature = "cron", feature = "rrule"))]
use serde_test::{Token, assert_ser_tokens};
use std::fmt::Debug;

#[cfg(feature = "rrule")]
#[test]
fn borrowed_and_transient_text_preserve_validated_values() {
    use chronoweave::rrule::Rule;
    use serde::{
        Deserialize as _,
        de::value::{BytesDeserializer, Error},
    };
    let expected = Rule::parse("FREQ=DAILY").expect("rule");
    let bytes = BytesDeserializer::<Error>::new(b"FREQ=DAILY");
    assert_eq!(Rule::deserialize(bytes).expect("UTF-8"), expected);
    Rule::deserialize(BytesDeserializer::<Error>::new(b"\xff")).expect_err("invalid UTF-8");
    assert_eq!(
        serde_json::from_reader::<_, Rule>(br#""FREQ=\u0044AILY""#.as_slice()).expect("reader"),
        expected
    );
    assert!(
        serde_json::from_str::<Rule>("false")
            .expect_err("non-string")
            .to_string()
            .contains("RFC 5545")
    );
}

#[cfg(feature = "periods")]
#[test]
fn period_configurations_round_trip_past_the_unfolding_limit() {
    use chronoweave::rrule::{PeriodSet, PeriodSpecification};
    fn round_trip<const D: usize>(input: &str, label: &str, len: usize) {
        let set = PeriodSet::<0, D>::parse(input, Some(label)).expect("unfolded");
        assert_eq!(
            PeriodSet::parse_bytes(input.as_bytes(), Some(label)).expect("bytes"),
            set
        );
        assert_eq!(
            set.format(Some(label)).expect("format").to_string().len(),
            len
        );
        let spec =
            PeriodSpecification::new(set, Some(label.into()), Policies::default()).expect("valid");
        let json = serde_json::to_string(&spec).expect("save");
        assert_eq!(
            serde_json::from_str::<PeriodSpecification<0, D>>(&json).expect("restore"),
            spec
        );
    }
    for len in [16_383, 16_384, 16_385] {
        use std::fmt::Write as _;
        let label = "x".repeat(len - "DTSTART;TZID=:20240101T000000\n".len());
        round_trip::<0>(
            &format!("DTSTART;TZID={label}:20240101T000000"),
            &label,
            len,
        );

        let mut text = String::from("DTSTART;TZID=Zone:20240101T000000\n");
        // Each EXDATE adds one byte compared with an RDATE.
        let exclusions = len - text.len() - 510 * "RDATE;TZID=Zone:20240102T000000\n".len();
        for n in 0..510 {
            let name = if n < exclusions { "EXDATE" } else { "RDATE" };
            writeln!(
                text,
                "{name};TZID=Zone:20240102T00{:02}{:02}",
                n / 60,
                n % 60
            )
            .expect("date");
        }
        round_trip::<510>(&text, "Zone", len);
    }
}

#[cfg(feature = "rrule")]
#[test]
fn streaming_a_saved_set_propagates_short_writes_in_every_field() {
    use chronoweave::rrule::{AllocRecurrenceSet, AllocRecurrenceSpecification, SetLimits};
    let set = AllocRecurrenceSet::parse(
        "DTSTART;TZID=Zone:20240101T000000",
        Some("Zone"),
        SetLimits { rules: 1, dates: 2 },
    )
    .expect("set");
    let saved = AllocRecurrenceSpecification::new(set, Some("Zone".into()), Policies::default())
        .expect("specification");
    assert_short_writes(&saved);
}

#[cfg(any(feature = "cron", feature = "rrule"))]
fn assert_short_writes(saved: &impl Serialize) {
    let json = serde_json::to_vec(saved).expect("complete JSON");
    let mut buffer = vec![0; json.len()];
    for len in 0..json.len() {
        let error = serde_json::to_writer(&mut buffer[..len], saved).expect_err("short write");
        assert!(error.is_io(), "length {len}: {error}");
        assert_eq!(buffer[..len], json[..len]);
    }
}

fn fixture<T: Serialize + DeserializeOwned + Eq + Debug>(json: &str, expected: T) {
    assert_eq!(
        serde_json::from_str::<T>(json).expect("literal fixture"),
        expected
    );
    assert_eq!(
        serde_json::to_value(expected).expect("serialize fixture"),
        serde_json::from_str::<serde_json::Value>(json).expect("literal JSON")
    );
}

#[cfg(feature = "rrule")]
#[test]
fn malformed_json_types_return_deserialization_errors_without_panicking() {
    use chronoweave::rrule::{AllocRecurrenceSpecification, RecurrenceSpecification, Rule, Start};
    fn reject<T: DeserializeOwned>() {
        for json in [
            "null",
            "true",
            "17",
            "[]",
            "{}",
            r#"{"properties":17,"tzid":false,"limits":[]}"#,
        ] {
            assert!(serde_json::from_str::<T>(json).is_err(), "{json}");
        }
    }
    reject::<Rule>();
    reject::<Start>();
    reject::<RecurrenceSpecification<1, 2>>();
    reject::<AllocRecurrenceSpecification>();
    #[cfg(feature = "periods")]
    {
        use chronoweave::rrule::{Duration, Period, PeriodSpecification};
        reject::<Duration>();
        reject::<Period>();
        reject::<PeriodSpecification<1, 2>>();
    }
}

#[cfg(feature = "rrule")]
#[test]
fn specification_constructors_and_valid_json_schemas_still_reject_invalid_content() {
    use chronoweave::rrule::{
        AllocRecurrenceSet, AllocRecurrenceSpecification, Error, RecurrenceSet,
        RecurrenceSpecification, SetLimits, Start, TimeDomain,
    };
    #[cfg(feature = "periods")]
    use chronoweave::rrule::{PeriodSet, PeriodSpecification};
    let start = Start::new(
        CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date"),
        TimeDomain::Zoned,
    );
    for label in [None, Some(String::new()), Some("A\nB".to_owned())] {
        let set = RecurrenceSet::<0, 0>::new(start).expect("set");
        assert_eq!(
            RecurrenceSpecification::new(set, label.clone(), Policies::default())
                .expect_err("invalid label"),
            Error::DomainMismatch
        );
        let set = AllocRecurrenceSet::new(start, SetLimits { rules: 0, dates: 0 }).expect("set");
        assert_eq!(
            AllocRecurrenceSpecification::new(set, label.clone(), Policies::default())
                .expect_err("invalid label"),
            Error::DomainMismatch
        );
        #[cfg(feature = "periods")]
        {
            let set = PeriodSet::new(RecurrenceSet::<0, 0>::new(start).expect("set"));
            assert_eq!(
                PeriodSpecification::new(set, label, Policies::default())
                    .expect_err("invalid label"),
                Error::DomainMismatch
            );
        }
    }
    for properties in [
        "",
        "DTSTART:invalid",
        "DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=0",
    ] {
        let json = serde_json::json!({ "properties": properties, "tzid": null, "policies": { "gap": "skip", "fold": "earlier" } });
        serde_json::from_value::<RecurrenceSpecification<1, 1>>(json.clone())
            .expect_err("invalid properties");
        #[cfg(feature = "periods")]
        serde_json::from_value::<PeriodSpecification<1, 1>>(json.clone())
            .expect_err("invalid properties");
        let mut dynamic = json;
        dynamic["limits"] = serde_json::json!({ "rules": 1, "dates": 1 });
        serde_json::from_value::<AllocRecurrenceSpecification>(dynamic)
            .expect_err("invalid properties");
    }
}

#[test]
fn core_json_contract_has_independent_literal_fixtures() {
    use chronoweave::core::{FoldPolicy, GapPolicy, Policies, Timestamp};
    fixture("[2000,2,29]", CivilDate::new(2000, 2, 29).expect("date"));
    fixture(
        "[2024,2,29,23,59,59]",
        CivilDateTime::new(2024, 2, 29, 23, 59, 59).expect("date"),
    );
    fixture("1704067200", Timestamp(1_704_067_200));
    for (json, value) in [
        (r#""skip""#, GapPolicy::Skip),
        (r#""shift_forward""#, GapPolicy::ShiftForward),
        (r#""clamp_forward""#, GapPolicy::ClampForward),
    ] {
        fixture(json, value);
    }
    for (json, value) in [
        (r#""earlier""#, FoldPolicy::Earlier),
        (r#""later""#, FoldPolicy::Later),
        (r#""both""#, FoldPolicy::Both),
    ] {
        fixture(json, value);
    }
    fixture(r#"{"gap":"skip","fold":"earlier"}"#, Policies::default());
    assert!(
        serde_json::from_str::<CivilDate>("[2000,2,30]")
            .expect_err("one invalid day")
            .to_string()
            .contains("invalid civil date")
    );
}

#[cfg(feature = "cron")]
#[test]
fn cron_json_contract_has_independent_literal_fixtures() {
    use chronoweave::cron::{CronSpecification, Dialect, Schedule};
    for (json, value) in [
        (r#""vixie""#, Dialect::Vixie),
        (r#""quartz""#, Dialect::Quartz),
        (r#""aws_event_bridge""#, Dialect::AwsEventBridge),
        (r#""cronos""#, Dialect::Cronos),
    ] {
        fixture(json, value);
    }
    let schedule = Schedule::parse("0 0 * * *", Dialect::Vixie).expect("schedule");
    assert_short_writes(&schedule);
    assert_ser_tokens(
        &schedule,
        &[
            Token::Struct {
                name: "ScheduleData",
                len: 2,
            },
            Token::Str("dialect"),
            Token::UnitVariant {
                name: "Dialect",
                variant: "vixie",
            },
            Token::Str("expression"),
            Token::Str("0 0 * * *"),
            Token::StructEnd,
        ],
    );
    fixture(
        r#"{"dialect":"vixie","expression":"0 0 * * *"}"#,
        schedule.clone(),
    );
    fixture(
        r#"{"schedule":{"dialect":"vixie","expression":"0 0 * * *"},"policies":{"gap":"skip","fold":"earlier"},"tzid":"Europe/Paris"}"#,
        CronSpecification::new(schedule, Some("Europe/Paris".into()), Policies::default())
            .expect("configuration"),
    );
}

#[cfg(feature = "rrule")]
#[test]
fn set_serializers_declare_the_fields_they_emit() {
    use chronoweave::rrule::{
        AllocRecurrenceSet, AllocRecurrenceSpecification, RecurrenceSet, RecurrenceSpecification,
        SetLimits,
    };
    let properties = "DTSTART:20240101T000000Z\n";
    let policies = Policies::default();
    let fixed = RecurrenceSpecification::new(
        RecurrenceSet::<0, 0>::parse(properties, None).expect("set"),
        None,
        policies,
    )
    .expect("specification");
    let tokens = |name, len| {
        vec![
            Token::Struct { name, len },
            Token::Str("properties"),
            Token::Str(properties),
            Token::Str("tzid"),
            Token::None,
            Token::Str("policies"),
            Token::Struct {
                name: "Policies",
                len: 2,
            },
            Token::Str("gap"),
            Token::UnitVariant {
                name: "GapPolicy",
                variant: "skip",
            },
            Token::Str("fold"),
            Token::UnitVariant {
                name: "FoldPolicy",
                variant: "earlier",
            },
            Token::StructEnd,
            Token::StructEnd,
        ]
    };
    assert_ser_tokens(&fixed, &tokens("SpecificationData", 3));
    #[cfg(feature = "periods")]
    let periods = {
        use chronoweave::rrule::{PeriodSet, PeriodSpecification};
        PeriodSpecification::new(
            PeriodSet::<0, 0>::parse(properties, None).expect("period set"),
            None,
            policies,
        )
        .expect("specification")
    };
    #[cfg(feature = "periods")]
    assert_ser_tokens(&periods, &tokens("Data", 3));
    let limits = SetLimits { rules: 1, dates: 2 };
    let dynamic = AllocRecurrenceSpecification::new(
        AllocRecurrenceSet::parse(properties, None, limits).expect("dynamic set"),
        None,
        policies,
    )
    .expect("specification");
    let mut tokens = tokens("Data", 4);
    tokens.pop();
    tokens.extend([
        Token::Str("limits"),
        Token::Struct {
            name: "SetLimits",
            len: 2,
        },
        Token::Str("rules"),
        Token::U64(1),
        Token::Str("dates"),
        Token::U64(2),
        Token::StructEnd,
        Token::StructEnd,
    ]);
    assert_ser_tokens(&dynamic, &tokens);
}

#[cfg(feature = "rrule")]
#[test]
fn recurrence_json_contract_has_independent_literal_fixtures() {
    use chronoweave::rrule::{
        AllocRecurrenceSet, AllocRecurrenceSpecification, RecurrenceSet, RecurrenceSpecification,
        Rule, SetLimits, Start, TimeDomain,
    };
    for (json, value) in [
        (r#""date""#, TimeDomain::Date),
        (r#""floating""#, TimeDomain::Floating),
        (r#""utc""#, TimeDomain::Utc),
        (r#""zoned""#, TimeDomain::Zoned),
    ] {
        fixture(json, value);
    }
    fixture(
        r#"{"local":[2024,1,1,0,0,0],"domain":"utc"}"#,
        Start::new(
            CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date"),
            TimeDomain::Utc,
        ),
    );
    fixture(
        r#""FREQ=DAILY;COUNT=2""#,
        Rule::parse("FREQ=DAILY;COUNT=2").expect("rule"),
    );
    fixture(r#"{"rules":1,"dates":2}"#, SetLimits { rules: 1, dates: 2 });
    let properties = "DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=2\n";
    fixture(
        r#"{"properties":"DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=2\n","tzid":null,"policies":{"gap":"skip","fold":"earlier"}}"#,
        RecurrenceSpecification::new(
            RecurrenceSet::<1, 2>::parse(properties, None).expect("set"),
            None,
            Policies::default(),
        )
        .expect("configuration"),
    );
    let saved = AllocRecurrenceSpecification::new(
        AllocRecurrenceSet::parse(properties, None, SetLimits { rules: 1, dates: 2 }).expect("set"),
        None,
        Policies::default(),
    )
    .expect("configuration");
    assert_eq!(saved.set().limits(), SetLimits { rules: 1, dates: 2 });
    assert_eq!(saved.policies(), Policies::default());
    fixture(
        r#"{"properties":"DTSTART:20240101T000000Z\nRRULE:FREQ=DAILY;COUNT=2\n","tzid":null,"policies":{"gap":"skip","fold":"earlier"},"limits":{"rules":1,"dates":2}}"#,
        saved,
    );
    let properties = "DTSTART;TZID=CustomUTC:20240101T000000\nRRULE:FREQ=DAILY;COUNT=2\n";
    fixture(
        r#"{"properties":"DTSTART;TZID=CustomUTC:20240101T000000\nRRULE:FREQ=DAILY;COUNT=2\n","tzid":"CustomUTC","policies":{"gap":"skip","fold":"earlier"},"limits":{"rules":1,"dates":2}}"#,
        AllocRecurrenceSpecification::new(
            AllocRecurrenceSet::parse(
                properties,
                Some("CustomUTC"),
                SetLimits { rules: 1, dates: 2 },
            )
            .expect("zoned set"),
            Some("CustomUTC".into()),
            Policies::default(),
        )
        .expect("zoned configuration"),
    );
}

#[cfg(all(feature = "rrule", feature = "periods"))]
#[test]
fn period_json_contract_has_independent_literal_fixtures() {
    use chronoweave::rrule::{Duration, Period, PeriodSet, PeriodSpecification, TimeDomain};
    fixture(
        r#""P1DT1800S""#,
        "P1DT30M".parse::<Duration>().expect("duration"),
    );
    assert!(
        serde_json::from_str::<Duration>(r#""P0D""#)
            .expect_err("one invalid duration")
            .to_string()
            .contains("invalid")
    );
    let period = Period::parse("20240101T090000Z/PT1H", TimeDomain::Utc).expect("period");
    assert_short_writes(&period);
    assert_ser_tokens(
        &period,
        &[
            Token::Struct {
                name: "Data",
                len: 2,
            },
            Token::Str("domain"),
            Token::UnitVariant {
                name: "TimeDomain",
                variant: "utc",
            },
            Token::Str("value"),
            Token::Str("20240101T090000Z/PT3600S"),
            Token::StructEnd,
        ],
    );
    fixture(
        r#"{"domain":"utc","value":"20240101T090000Z/PT3600S"}"#,
        period,
    );
    let set = PeriodSet::<1, 2>::parse(
        "DTSTART:20240101T090000Z\nRDATE;VALUE=PERIOD:20240102T090000Z/PT1H\n",
        None,
    )
    .expect("period set");
    let saved =
        PeriodSpecification::new(set.clone(), None, Policies::default()).expect("configuration");
    assert_eq!(saved.set(), &set);
    assert_eq!(saved.policies(), Policies::default());
    fixture(
        r#"{"properties":"DTSTART:20240101T090000Z\nRDATE:20240102T090000Z\nRDATE;VALUE=PERIOD:20240102T090000Z/PT3600S\n","tzid":null,"policies":{"gap":"skip","fold":"earlier"}}"#,
        saved,
    );
    fixture(
        r#"{"properties":"DTSTART;TZID=CustomUTC:20240101T090000\nRDATE;TZID=CustomUTC:20240102T090000\nRDATE;VALUE=PERIOD;TZID=CustomUTC:20240102T090000/PT3600S\n","tzid":"CustomUTC","policies":{"gap":"skip","fold":"earlier"}}"#,
        PeriodSpecification::new(
            PeriodSet::<1, 2>::parse(
                "DTSTART;TZID=CustomUTC:20240101T090000\n\
                 RDATE;TZID=CustomUTC;VALUE=PERIOD:20240102T090000/PT1H",
                Some("CustomUTC"),
            )
            .expect("zoned periods"),
            Some("CustomUTC".into()),
            Policies::default(),
        )
        .expect("zoned configuration"),
    );
    serde_json::from_str::<Period>(r#"{"domain":"utc","value":"20240101T090000Z/PT0H"}"#)
        .expect_err("zero duration");
}

#[test]
fn civil_deserialization_preserves_constructor_validation() {
    for malformed in ["null", "[2024,2]"] {
        serde_json::from_str::<CivilDate>(malformed).expect_err("malformed date tuple");
        serde_json::from_str::<CivilDateTime>(malformed).expect_err("malformed datetime tuple");
    }
    serde_json::from_str::<CivilDate>("[2024,2,30]").expect_err("invalid input");
    serde_json::from_str::<CivilDateTime>("[2024,1,1,24,0,0]").expect_err("invalid input");
    serde_json::from_str::<CivilDate>("[0,1,1]").expect_err("invalid input");
    let d = CivilDateTime::new(2024, 2, 29, 23, 59, 59).expect("date");
    let date = CivilDate::new(2000, 2, 29).expect("leap date");
    assert_eq!(
        serde_json::from_str::<CivilDate>(&serde_json::to_string(&date).expect("serialize date"))
            .expect("deserialize date"),
        date
    );
    assert_eq!(
        serde_json::from_str::<CivilDateTime>(&serde_json::to_string(&d).expect("serialize"))
            .expect("deserialize"),
        d
    );
}
#[cfg(feature = "cron")]
#[test]
fn cron_specification_roundtrips_dialect_policies_and_timezone_metadata() {
    use chronoweave::cron::{CronSpecification, Dialect, Schedule};
    for d in [
        Dialect::Vixie,
        Dialect::Quartz,
        Dialect::AwsEventBridge,
        Dialect::Cronos,
    ] {
        let s = Schedule::parse("@daily", d).expect("schedule");
        let policies = Policies {
            gap: GapPolicy::ShiftForward,
            fold: FoldPolicy::Both,
        };
        let spec =
            CronSpecification::new(s, Some("Custom:A;B".into()), policies).expect("specification");
        let json = serde_json::to_string(&spec).expect("serialize");
        let decoded: CronSpecification = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(decoded.schedule(), spec.schedule());
        assert_eq!(decoded.policies(), policies);
        assert_eq!(decoded.tzid(), Some("Custom:A;B"));
    }
    serde_json::from_str::<Schedule>(r#"{"dialect":"vixie","expression":"0 0 99 * *"}"#)
        .expect_err("invalid input");
    serde_json::from_str::<Schedule>(r#"{"dialect":"made_up","expression":"@daily"}"#)
        .expect_err("invalid input");
    serde_json::from_str::<CronSpecification>(r#"{"schedule":{"dialect":"cronos","expression":"@daily"},"policies":{"gap":"skip","fold":"earlier"},"tzid":""}"#).expect_err("invalid input");
}
#[cfg(feature = "rrule")]
#[test]
fn recurrence_serde_preserves_domains_labels_counts_and_capacity_validation() {
    use chronoweave::{
        core::Utc,
        rrule::{RecurrenceSet, RecurrenceSpecification, Rule, Start, TimeDomain},
    };
    let set=RecurrenceSet::<1,2>::parse("DTSTART;TZID=\"Custom:A;B\":20240101T000000\nRRULE:FREQ=DAILY;COUNT=3\nRDATE:20240105T000000Z\nEXDATE:20240102T000000Z",Some("Custom:A;B")).expect("set");
    let policies = Policies {
        gap: GapPolicy::ClampForward,
        fold: FoldPolicy::Later,
    };
    let spec = RecurrenceSpecification::new(set, Some("Custom:A;B".into()), policies)
        .expect("specification");
    let json = serde_json::to_string(&spec).expect("serialize");
    let back: RecurrenceSpecification<1, 2> = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.tzid(), Some("Custom:A;B"));
    assert_eq!(back.policies(), policies);
    assert_eq!(
        back.set().cursor(&Utc).expect("cursor").collect::<Vec<_>>(),
        spec.set().cursor(&Utc).expect("cursor").collect::<Vec<_>>()
    );
    serde_json::from_str::<RecurrenceSpecification<0, 0>>(&json).expect_err("invalid input");
    serde_json::from_str::<Rule>(r#""FREQ=DAILY;COUNT=0""#).expect_err("invalid input");
    serde_json::from_str::<Start>(r#"{"local":[2024,1,1,1,0,0],"domain":"date"}"#)
        .expect_err("invalid input");
    let rule = Rule::parse("FREQ=MONTHLY;BYDAY=-1FR;COUNT=3").expect("rule");
    let back: Rule = serde_json::from_str(&serde_json::to_string(&rule).expect("serialize"))
        .expect("deserialize");
    assert_eq!(back.to_string(), rule.to_string());
    let start = Start::new(
        CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date"),
        TimeDomain::Date,
    );
    assert_eq!(
        serde_json::from_str::<Start>(&serde_json::to_string(&start).expect("serialize start"))
            .expect("deserialize start"),
        start
    );
    let invalid = Start::new(
        CivilDateTime::new(2024, 1, 1, 1, 0, 0).expect("date"),
        TimeDomain::Date,
    );
    serde_json::to_string(&invalid).expect_err("invalid DATE clock");
}

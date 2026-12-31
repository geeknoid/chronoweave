use super::{Config, Meter, Region, consume, no_alloc, signed};
use chronoweave::{
    core::{CivilDateTime, Timestamp, Utc},
    rrule::{AllocRecurrenceSet, Frequency, RuleBuilder, RuleField, SetLimits, Start, TimeDomain},
};
use std::hint::black_box;

const MILLION: usize = 1_000_000;

pub(super) fn matrix(config: &mut Config<'_>, rows: &mut Vec<String>) {
    let start = Start::new(
        CivilDateTime::from_unix_seconds(0).unwrap(),
        TimeDomain::Utc,
    );
    dates(config, rows, start);
    rule_streams(config, rows, start);
}

fn dates(config: &mut Config<'_>, rows: &mut Vec<String>, start: Start) {
    for order in ["sorted", "permuted"] {
        if !config.row(super::DATES) {
            continue;
        }
        let build = move || {
            let mut set = AllocRecurrenceSet::new(
                start,
                SetLimits {
                    rules: 0,
                    dates: MILLION,
                },
            )
            .unwrap();
            for i in 0..MILLION {
                let step = if order == "sorted" {
                    signed(i)
                } else {
                    (signed(i) * 618_033) % signed(MILLION)
                } + 1;
                let date = Start::new(
                    CivilDateTime::from_unix_seconds(step).unwrap(),
                    TimeDomain::Utc,
                );
                set.add_rdate_value(date).unwrap();
                if step % 2 == 0 {
                    set.add_exdate_value(date).unwrap();
                }
            }
            set
        };
        let name = format!("scale/dates/{order}");
        let region = Region::new(Meter);
        let set = build();
        let stats = region.change();
        let set = config.keep(set);
        let query = move || set.next_after(black_box(Timestamp(999_997)), &Utc).unwrap();
        no_alloc(|| {
            assert_eq!(query().unwrap().instant, Timestamp(999_999));
            assert_eq!(consume(set.cursor(&Utc).unwrap()), MILLION / 2 + 1);
        });
        config.timed("build", None, true, build);
        config.timed("seek", None, true, query);
        config.timed("stream", None, true, move || {
            consume(set.cursor(&Utc).unwrap())
        });
        rows.push(
            serde_json::json!({
                "name": name, "inclusions": MILLION, "exclusions": MILLION/2,
                "phases": {"build":config.id("build"), "seek":config.id("seek"), "stream":config.id("stream")},
                "set_bytes": stats.bytes_allocated - stats.bytes_deallocated,
                "allocations": stats.allocations, "reallocations": stats.reallocations,
            })
            .to_string(),
        );
    }
}

fn rule_streams(config: &mut Config<'_>, rows: &mut Vec<String>, start: Start) {
    for (rules, limit, filtered) in [
        (16_384, 1024, false),
        (16_384, 1024, true),
        (MILLION, 1, false),
    ] {
        if !config.row(if rules == MILLION {
            super::MILLION_RULES
        } else {
            super::RULES
        }) {
            continue;
        }
        let kind = if filtered { "daily" } else { "rules" };
        let name = format!("scale/{kind}/{rules}/first_{limit}");
        let region = Region::new(Meter);
        let mut set = AllocRecurrenceSet::new(start, SetLimits { rules, dates: 0 }).unwrap();
        for i in 1..=rules {
            let mut builder = RuleBuilder::new(if filtered {
                Frequency::Daily
            } else {
                Frequency::Secondly
            });
            if filtered {
                let second = i16::try_from(rules - i + 1).unwrap();
                builder
                    .filter(RuleField::Hour, &[second / 3600])
                    .unwrap()
                    .filter(RuleField::Minute, &[second / 60 % 60])
                    .unwrap()
                    .filter(RuleField::Second, &[second % 60])
                    .unwrap();
            } else {
                builder.interval(u32::try_from(rules + i).unwrap()).unwrap();
            }
            set.add_rule(builder.build().unwrap()).unwrap();
        }
        let stats = region.change();
        let set = config.keep(set);
        let query = move || set.between(Timestamp(1).., limit, &Utc).unwrap();
        let region = Region::new(Meter);
        let mut stream = query();
        let storage = region.change();
        no_alloc(|| {
            for i in 1..=limit {
                assert_eq!(
                    stream.next().unwrap().unwrap().instant,
                    Timestamp(signed(if filtered { i } else { rules + i }))
                );
            }
            assert!(stream.next().is_none());
        });
        drop(stream);
        config.measure("first", move || consume(query()));
        let mut phases = serde_json::json!({"first":config.id("first")});
        if rules == MILLION {
            let next = move || set.next_after(black_box(Timestamp(0)), &Utc).unwrap();
            no_alloc(|| assert_eq!(next().unwrap().instant, Timestamp(signed(rules + 1))));
            config.measure("next_after", next);
            phases["next_after"] = config.id("next_after").into();
        }
        rows.push(serde_json::json!({
            "name":name, "phases":phases, "rules":rules, "set_bytes":stats.bytes_allocated - stats.bytes_deallocated,
            "window_bytes":storage.bytes_allocated - storage.bytes_deallocated,
        }).to_string());
    }
}

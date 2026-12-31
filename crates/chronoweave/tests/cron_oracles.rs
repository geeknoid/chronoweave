//! Compare schedules whose semantics agree across all three engines.
#![cfg(feature = "cron")]
use chrono::DateTime;
use chronoweave::{
    core::{Policies, Timestamp, Utc},
    cron::{Dialect, Schedule},
};
use std::str::FromStr as _;

#[test]
fn standard_cron_matches_two_independent_rust_engines() {
    for expression in [
        "* * * * * *",
        "*/7 */11 * * * *",
        "0 0 0 * * FRI",
        "0 5,35 2,9,18 * * MON-FRI",
        "0 0 0 29 FEB *",
        "0 0 0 31 * *",
        "0 0 0 1,15 JAN,MAR,JUL *",
        "10-40/7 5-55/13 3-20/5 * * *",
        "0 0 0 * * SUN",
        "0 0 0 * * MON,WED,FRI",
    ] {
        let schedule = Schedule::parse(expression, Dialect::Vixie).expect("cron expression");
        let reference = cron::Schedule::from_str(&format!("{expression} *")).expect("reference");
        let croner = croner::Cron::from_str(expression).expect("reference");
        let mut after = Timestamp(1_704_067_200);
        for _ in 0..16 {
            let date = DateTime::from_timestamp(after.0, 0).expect("UTC date");
            let expected = reference
                .after(&date)
                .next()
                .expect("reference")
                .timestamp();
            assert_eq!(
                croner
                    .find_next_occurrence(&date, false)
                    .expect("reference")
                    .timestamp(),
                expected,
                "{expression}",
            );
            let actual = schedule
                .next_after(after, &Utc, Policies::default())
                .expect("resolution")
                .expect("occurrence");
            assert_eq!(actual.0, expected, "{expression}");
            assert!(actual > after);
            after = actual;
        }
    }
}

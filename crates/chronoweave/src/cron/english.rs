use super::{Label, Language};

/// English words and names for schedule descriptions.
#[derive(Clone, Copy, Debug, Default)]
pub struct English;

impl Language for English {
    fn text(&self, label: Label) -> &str {
        match label {
            Label::Match => "Match",
            Label::Seconds => "seconds",
            Label::Minutes => "minutes",
            Label::Hours => "hours",
            Label::Months => "months",
            Label::Years => "years",
            Label::Days => "day rules",
            Label::Any => "any",
            Label::Or => "or",
            Label::And => "and",
            Label::LastDay => "last day of month",
            Label::Nearest => "nearest weekday to day",
            Label::LastBusinessDay => "last business day of month",
            Label::Last => "last",
            Label::Occurrence => "occurrence",
            Label::Of => "of",
            Label::Startup => "Run at startup; no timed occurrences",
        }
    }
    fn month(&self, index: u8) -> &str {
        [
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
        ]
        .get(usize::from(index.wrapping_sub(1)))
        .copied()
        .unwrap_or("?")
    }
    fn weekday(&self, index: u8) -> &str {
        [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ]
        .get(usize::from(index))
        .copied()
        .unwrap_or("?")
    }
}

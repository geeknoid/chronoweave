use super::{Duration, Error, Start, TimeDomain};
use super::{recurrence_set::explicit, rule::parse_date_value};
use crate::core::{CivilDateTime, TimeZoneResolver, Timestamp};
use ::core::fmt;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum End {
    At(Start),
    Duration(Duration),
}

/// An explicit recurrence interval with a start and an end time or duration.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Period {
    start: Start,
    end: End,
}
impl Period {
    /// A period with an explicit endpoint in the same time domain.
    ///
    /// # Errors
    /// Rejects DATE values, domain differences and non-increasing endpoints.
    pub fn ending_at(start: Start, end: Start) -> Result<Self, Error> {
        if start.domain == TimeDomain::Date || start.domain != end.domain {
            return Err(Error::DomainMismatch);
        }
        if end.local <= start.local {
            return Err(Error::InvalidRule);
        }
        Ok(Self {
            start,
            end: End::At(end),
        })
    }
    /// A period with a positive nominal-day/elapsed-second duration.
    ///
    /// # Errors
    /// Rejects DATE values and durations beyond supported calendar bounds.
    pub fn lasting(start: Start, duration: Duration) -> Result<Self, Error> {
        if start.domain == TimeDomain::Date {
            return Err(Error::DomainMismatch);
        }
        start
            .local
            .checked_add_seconds(
                i64::from(duration.days()) * 86_400 + i64::from(duration.seconds()),
            )
            .ok_or(Error::InvalidRule)?;
        Ok(Self {
            start,
            end: End::Duration(duration),
        })
    }
    /// Parse a start/end or start/duration RDATE PERIOD value.
    ///
    /// `domain` interprets values without Z. UTC inputs must consistently use Z.
    /// Second 60 becomes 59. Endpoints that then coincide are invalid.
    ///
    /// # Errors
    /// Rejects malformed values, DATE mixtures, domains and nonpositive periods.
    pub fn parse(value: impl AsRef<str>, domain: TimeDomain) -> Result<Self, Error> {
        let value = value.as_ref();
        let (a, b) = value.split_once('/').ok_or(Error::InvalidRule)?;
        let start = date(a, domain)?;
        if b.starts_with(
            // #[gamma::skip(collection.reverse_array, tag = "equivalent", reason = "Prefix character alternatives are an unordered set.")]
            ['P', 'p', '+'],
        ) {
            Self::lasting(start, Duration::parse(b)?)
        } else {
            Self::ending_at(start, date(b, domain)?)
        }
    }
    /// Start and domain.
    #[must_use]
    pub const fn start(self) -> Start {
        self.start
    }
    /// Original explicit endpoint, if this was not a duration form.
    #[must_use]
    pub const fn end(self) -> Option<Start> {
        match self.end {
            End::At(v) => Some(v),
            End::Duration(_) => None,
        }
    }
    /// Original duration, if this was not an endpoint form.
    #[must_use]
    pub const fn duration(self) -> Option<Duration> {
        match self.end {
            End::Duration(v) => Some(v),
            End::At(_) => None,
        }
    }
    /// Return UTC start and end instants using explicit-date timezone rules.
    ///
    /// Repeated clock readings use the earlier instant.
    /// Skipped clock readings use the offset before the clock change.
    ///
    /// # Errors
    /// Propagates backend failures and rejects non-increasing resolved endpoints.
    pub fn resolve<Z: TimeZoneResolver + ?Sized>(
        self,
        zone: &Z,
    ) -> Result<(Timestamp, Timestamp), Error> {
        let first = explicit(self.start, zone)?.instant;
        let end = match self.end {
            End::At(v) => explicit(v, zone)?.instant,
            End::Duration(d) => {
                let day = nominal_day(self.start.local, d.days());
                let midnight_shifted = if d.days() == 0 {
                    first
                } else {
                    explicit(Start::new(day, self.start.domain), zone)?.instant
                };
                // Valid resolutions differ from bounded civil timestamps by an i32 offset.
                let end = Timestamp(midnight_shifted.0 + i64::from(d.seconds()));
                if self.start.domain != TimeDomain::Utc {
                    zone.local_at(end)?;
                }
                end
            }
        };
        if end <= first {
            return Err(Error::InvalidRule);
        }
        Ok((first, end))
    }
}
fn date(text: &str, domain: TimeDomain) -> Result<Start, Error> {
    let start = parse_date_value(text)?;
    match start.domain {
        TimeDomain::Utc if domain != TimeDomain::Date => Ok(start),
        TimeDomain::Floating if matches!(domain, TimeDomain::Floating | TimeDomain::Zoned) => {
            Ok(Start::new(start.local, domain))
        }
        _ => Err(Error::DomainMismatch),
    }
}
fn nominal_day(start: CivilDateTime, days: u32) -> CivilDateTime {
    start
        .checked_add_seconds(i64::from(days) * 86_400)
        .expect("the constructor validated the full positive duration")
}
impl fmt::Display for Period {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        super::format::write_date(f, self.start)?;
        f.write_str("/")?;
        match self.end {
            End::At(v) => super::format::write_date(f, v),
            End::Duration(d) => write!(f, "{d}"),
        }
    }
}

#[cfg(feature = "serde")]
mod serialization {
    use super::{Period, TimeDomain};
    use crate::core::DisplayText;
    use alloc::borrow::Cow;
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser::SerializeStruct as _};

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Data<'a> {
        domain: TimeDomain,
        #[serde(borrow)]
        value: Cow<'a, str>,
    }

    impl Serialize for Period {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut fields = serializer.serialize_struct("Data", 2)?;
            fields.serialize_field("domain", &self.start().domain)?;
            fields.serialize_field("value", &DisplayText(self))?;
            fields.end()
        }
    }

    impl<'de> Deserialize<'de> for Period {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let data = Data::deserialize(deserializer)?;
            Self::parse(&data.value, data.domain).map_err(de::Error::custom)
        }
    }
}

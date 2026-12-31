use super::cursor::validate_start;
use super::{Error, RecurrenceSet, Rule, Start, TimeDomain};
use crate::core::{CivilDateTime, DisplayText, Policies};
use alloc::{borrow::Cow, string::String};
use core::{
    fmt,
    marker::PhantomData,
    str::{self, FromStr},
};
use serde::{
    Deserialize, Deserializer, Serialize, Serializer, de,
    ser::{self, SerializeStruct as _},
};

pub(super) fn parse_text<'de, D: Deserializer<'de>, T: FromStr<Err = Error>>(
    deserializer: D,
) -> Result<T, D::Error> {
    struct Text<T>(PhantomData<T>);
    impl<T: FromStr<Err = Error>> de::Visitor<'_> for Text<T> {
        type Value = T;
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("an RFC 5545 string")
        }
        fn visit_str<E: de::Error>(self, v: &str) -> Result<T, E> {
            v.parse().map_err(E::custom)
        }
        fn visit_bytes<E: de::Error>(self, v: &[u8]) -> Result<T, E> {
            self.visit_str(str::from_utf8(v).map_err(E::custom)?)
        }
    }
    deserializer.deserialize_str(Text(PhantomData))
}

pub(super) fn save_set<S: Serializer>(
    serializer: S,
    name: &'static str,
    properties: &dyn fmt::Display,
    tzid: Option<&str>,
    policies: Policies,
    limits: Option<super::SetLimits>,
) -> Result<S::Ok, S::Error> {
    let mut fields = serializer.serialize_struct(name, 3 + usize::from(limits.is_some()))?;
    fields.serialize_field("properties", &DisplayText(properties))?;
    fields.serialize_field("tzid", &tzid)?;
    fields.serialize_field("policies", &policies)?;
    if let Some(limits) = limits {
        fields.serialize_field("limits", &limits)?;
    }
    fields.end()
}

impl Serialize for Rule {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for Rule {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        parse_text(deserializer)
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StartData {
    local: CivilDateTime,
    domain: TimeDomain,
}
impl Serialize for Start {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        validate_start(*self).map_err(ser::Error::custom)?;
        StartData {
            local: self.local,
            domain: self.domain,
        }
        .serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for Start {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = StartData::deserialize(deserializer)?;
        let start = Self::new(v.local, v.domain);
        validate_start(start).map_err(de::Error::custom)?;
        Ok(start)
    }
}
/// Save or load recurrence properties with a timezone label and application policies.
///
/// JSON contains `properties` as canonical RFC content, a nullable `tzid` string, and `policies: {gap, fold}`.
/// Loading rejects invalid properties, timezone labels, and capacity overflow.
/// The stored application policies do not change RFC rule iteration.
/// This configuration stores no resolver or cursor state.
/// Supply a resolver for the stored timezone when you query the set.
///
/// ```
/// use chronoweave::{
///     core::Policies,
///     rrule::{RecurrenceSet, RecurrenceSpecification},
/// };
/// let set = RecurrenceSet::<1, 2>::parse(
///     "DTSTART:20240101T090000Z\nRRULE:FREQ=DAILY;COUNT=2", None,
/// )?;
/// let saved = RecurrenceSpecification::new(set, None, Policies::default())?;
/// let json = serde_json::to_string(&saved)?;
/// assert_eq!(serde_json::from_str::<RecurrenceSpecification<1, 2>>(&json)?, saved);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct RecurrenceSpecification<const R: usize = 4, const D: usize = 32> {
    set: RecurrenceSet<R, D>,
    tzid: Option<String>,
    policies: Policies,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpecificationData<'a> {
    #[serde(borrow)]
    properties: Cow<'a, str>,
    tzid: Option<String>,
    policies: Policies,
}
impl<const R: usize, const D: usize> RecurrenceSpecification<R, D> {
    /// Store a set with the caller's timezone label and application policies.
    ///
    /// # Errors
    /// Rejects absent or invalid timezone labels for zoned specifications.
    pub fn new(
        set: RecurrenceSet<R, D>,
        tzid: Option<String>,
        policies: Policies,
    ) -> Result<Self, Error> {
        set.format(tzid.as_deref())?;
        Ok(Self {
            set,
            tzid,
            policies,
        })
    }
    /// Compiled recurrence set.
    #[must_use]
    pub const fn set(&self) -> &RecurrenceSet<R, D> {
        &self.set
    }
    /// Caller-supplied timezone label.
    #[must_use]
    pub fn tzid(&self) -> Option<&str> {
        self.tzid.as_deref()
    }
    /// Stored application policies.
    #[must_use]
    pub const fn policies(&self) -> Policies {
        self.policies
    }
}
impl<const R: usize, const D: usize> Serialize for RecurrenceSpecification<R, D> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Construction validates the label and domains of this immutable recurrence specification before serialization.")]
        let description = self.set.format(self.tzid()).map_err(ser::Error::custom)?;
        save_set(
            serializer,
            "SpecificationData",
            &description,
            self.tzid(),
            self.policies,
            None,
        )
    }
}
impl<'de, const R: usize, const D: usize> Deserialize<'de> for RecurrenceSpecification<R, D> {
    fn deserialize<Ds: Deserializer<'de>>(deserializer: Ds) -> Result<Self, Ds::Error> {
        let v = SpecificationData::deserialize(deserializer)?;
        let set =
            RecurrenceSet::parse(&v.properties, v.tzid.as_deref()).map_err(de::Error::custom)?;
        Self::new(set, v.tzid, v.policies).map_err(de::Error::custom)
    }
}

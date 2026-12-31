use super::{AllocRecurrenceSet, Error, SetLimits};
use crate::core::Policies;
use alloc::{borrow::Cow, string::String};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser};

/// A saved runtime-sized set with its limits, timezone label, and application policies.
///
/// ```
/// use chronoweave::{core::Policies, rrule::{AllocRecurrenceSet, AllocRecurrenceSpecification, SetLimits}};
/// let limits = SetLimits { rules: 2, dates: 10 };
/// let set = AllocRecurrenceSet::parse("DTSTART;TZID=Europe/Paris:20240101T090000", Some("Europe/Paris"), limits)?;
/// let saved = AllocRecurrenceSpecification::new(set, Some("Europe/Paris".into()), Policies::default())?;
/// let json = serde_json::to_string(&saved)?;
/// let restored: AllocRecurrenceSpecification = serde_json::from_str(&json)?;
/// assert_eq!(restored.set().limits(), limits);
/// assert_eq!(restored.tzid(), Some("Europe/Paris"));
/// assert_eq!(restored, saved);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AllocRecurrenceSpecification {
    set: AllocRecurrenceSet,
    tzid: Option<String>,
    policies: Policies,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Data<'a> {
    #[serde(borrow)]
    properties: Cow<'a, str>,
    tzid: Option<String>,
    policies: Policies,
    limits: SetLimits,
}

impl AllocRecurrenceSpecification {
    /// Store a set and the external configuration needed to restore it.
    ///
    /// # Errors
    /// Rejects absent or invalid labels for zoned sets.
    pub fn new(
        set: AllocRecurrenceSet,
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

    /// Compiled set, including its storage limits.
    #[must_use]
    pub const fn set(&self) -> &AllocRecurrenceSet {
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

impl Serialize for AllocRecurrenceSpecification {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Construction already validated this immutable set with the same timezone label.")]
        let properties = self.set.format(self.tzid()).map_err(ser::Error::custom)?;
        super::recurrence_specification::save_set(
            serializer,
            "Data",
            &properties,
            self.tzid(),
            self.policies,
            Some(self.set.limits()),
        )
    }
}

impl<'de> Deserialize<'de> for AllocRecurrenceSpecification {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let data = Data::deserialize(deserializer)?;
        let set = AllocRecurrenceSet::parse(&data.properties, data.tzid.as_deref(), data.limits)
            .map_err(de::Error::custom)?;
        Self::new(set, data.tzid, data.policies).map_err(de::Error::custom)
    }
}

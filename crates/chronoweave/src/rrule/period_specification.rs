use super::{Error, PeriodSet};
use crate::core::Policies;
use alloc::{borrow::Cow, string::String};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser};

/// Saved period properties with a timezone label and application policies.
///
/// ```
/// use chronoweave::{core::{FoldPolicy, GapPolicy, Policies}, rrule::{PeriodSet, PeriodSpecification}};
/// let set = PeriodSet::<0, 1>::parse(
///     "DTSTART:20240101T090000Z\nRDATE;VALUE=PERIOD:20240102T090000Z/PT1H", None,
/// )?;
/// let policies = Policies { gap: GapPolicy::Skip, fold: FoldPolicy::Both };
/// let saved = PeriodSpecification::new(set, None, policies)?;
/// let json = serde_json::to_string(&saved)?;
/// let restored: PeriodSpecification<0, 1> = serde_json::from_str(&json)?;
/// assert_eq!(restored.policies(), policies);
/// assert_eq!(restored, saved);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PeriodSpecification<const R: usize = 4, const D: usize = 32> {
    set: PeriodSet<R, D>,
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
}

impl<const R: usize, const D: usize> PeriodSpecification<R, D> {
    /// Store periods with the external configuration needed to restore them.
    ///
    /// # Errors
    /// Rejects inconsistent sets and absent or invalid timezone labels.
    pub fn new(
        set: PeriodSet<R, D>,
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

    /// Compiled periods and their recurrence set.
    #[must_use]
    pub const fn set(&self) -> &PeriodSet<R, D> {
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

impl<const R: usize, const D: usize> Serialize for PeriodSpecification<R, D> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Construction already validated these immutable periods with the same timezone label.")]
        let properties = self.set.format(self.tzid()).map_err(ser::Error::custom)?;
        super::recurrence_specification::save_set(
            serializer,
            "Data",
            &properties,
            self.tzid(),
            self.policies,
            None,
        )
    }
}

impl<'de, const R: usize, const D: usize> Deserialize<'de> for PeriodSpecification<R, D> {
    fn deserialize<Ds: Deserializer<'de>>(deserializer: Ds) -> Result<Self, Ds::Error> {
        let data = Data::deserialize(deserializer)?;
        let set =
            PeriodSet::parse(&data.properties, data.tzid.as_deref()).map_err(de::Error::custom)?;
        Self::new(set, data.tzid, data.policies).map_err(de::Error::custom)
    }
}

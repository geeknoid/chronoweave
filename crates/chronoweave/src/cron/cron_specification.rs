use super::{Dialect, ParseError, Schedule};
use crate::core::{DisplayText, Policies, valid_time_zone_label};
use alloc::{borrow::Cow, string::String};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser::SerializeStruct as _};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleData<'a> {
    dialect: Dialect,
    #[serde(borrow)]
    expression: Cow<'a, str>,
}
impl Serialize for Schedule {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("ScheduleData", 2)?;
        fields.serialize_field("dialect", &self.dialect())?;
        fields.serialize_field("expression", &DisplayText(self))?;
        fields.end()
    }
}
impl<'de> Deserialize<'de> for Schedule {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = ScheduleData::deserialize(deserializer)?;
        Self::parse(&value.expression, value.dialect).map_err(de::Error::custom)
    }
}
/// Save or load a cron schedule, query policies, and an optional timezone label.
///
/// JSON contains `schedule: {dialect, expression}`, `policies: {gap, fold}`, and a nullable `tzid` string.
/// Dialect and policy names use `snake_case`.
/// Loading rejects invalid schedules and labels.
/// This configuration stores no resolver or cursor state.
/// Supply a resolver for the stored timezone when you query the schedule.
///
/// ```
/// use chronoweave::{
///     core::Policies,
///     cron::{CronSpecification, Dialect, Schedule},
/// };
/// let schedule = Schedule::parse("0 9 * * *", Dialect::Vixie)?;
/// let saved = CronSpecification::new(schedule, None, Policies::default())?;
/// let json = serde_json::to_string(&saved)?;
/// assert_eq!(serde_json::from_str::<CronSpecification>(&json)?, saved);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
pub struct CronSpecification {
    schedule: Schedule,
    policies: Policies,
    tzid: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpecificationData {
    schedule: Schedule,
    policies: Policies,
    tzid: Option<String>,
}
impl CronSpecification {
    /// Store a schedule with the caller's timezone label and query policies.
    ///
    /// # Errors
    /// Rejects empty labels, quotes, and ASCII control characters.
    pub fn new(
        schedule: Schedule,
        tzid: Option<String>,
        policies: Policies,
    ) -> Result<Self, ParseError> {
        if tzid
            .as_deref()
            .is_some_and(|label| !valid_time_zone_label(label))
        {
            return Err(ParseError::Syntax);
        }
        Ok(Self {
            schedule,
            policies,
            tzid,
        })
    }
    /// Compiled schedule.
    #[must_use]
    pub const fn schedule(&self) -> &Schedule {
        &self.schedule
    }
    /// Explicit query policies.
    #[must_use]
    pub const fn policies(&self) -> Policies {
        self.policies
    }
    /// The caller's timezone label, not a loaded timezone resolver.
    #[must_use]
    pub fn tzid(&self) -> Option<&str> {
        self.tzid.as_deref()
    }
}
impl<'de> Deserialize<'de> for CronSpecification {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let v = SpecificationData::deserialize(deserializer)?;
        Self::new(v.schedule, v.tzid, v.policies).map_err(de::Error::custom)
    }
}

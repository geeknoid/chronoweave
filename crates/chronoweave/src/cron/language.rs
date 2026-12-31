/// A word or phrase that a schedule description needs from a language provider.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Label {
    /// Introduction.
    Match,
    /// Seconds field.
    Seconds,
    /// Minutes field.
    Minutes,
    /// Hours field.
    Hours,
    /// Months field.
    Months,
    /// Years field.
    Years,
    /// Day-rule introduction.
    Days,
    /// Unrestricted values.
    Any,
    /// Connects alternative conditions with "or".
    Or,
    /// Connects required conditions with "and".
    And,
    /// Last day of month.
    LastDay,
    /// Nearest weekday to the following day number.
    Nearest,
    /// Last Monday-to-Friday day.
    LastBusinessDay,
    /// Last weekday occurrence.
    Last,
    /// Ordinal occurrence introduction.
    Occurrence,
    /// Ordinal occurrence connector.
    Of,
    /// Startup-only schedule.
    Startup,
}

/// Supply words and names for descriptions in your application's language.
///
/// Month indices are 1 through 12.
/// Weekday indices are Sunday=0 through Saturday=6.
/// Descriptions use the schedule's conditions directly, not translations of finished English text.
///
/// ```
/// use chronoweave::cron::{Dialect, English, Label, Language, Schedule};
/// struct AppLanguage;
/// impl Language for AppLanguage {
///     fn text(&self, label: Label) -> &str {
///         if label == Label::Match { "Run" } else { English.text(label) }
///     }
///     fn month(&self, index: u8) -> &str { English.month(index) }
///     fn weekday(&self, index: u8) -> &str { English.weekday(index) }
/// }
/// let schedule = Schedule::parse("0 9 * * *", Dialect::Vixie)?;
/// assert!(schedule.describe_with(&AppLanguage).to_string().starts_with("Run"));
/// # Ok::<(), chronoweave::cron::ParseError>(())
/// ```
pub trait Language {
    /// Return the word or phrase for a description label.
    fn text(&self, label: Label) -> &str;
    /// Localized month name.
    fn month(&self, index: u8) -> &str;
    /// Localized weekday name.
    fn weekday(&self, index: u8) -> &str;
}

//! How the last run of setup ended. Setup writes it, the app shows it.

use crate::version::AppVersion;
use std::{fmt, str::FromStr};

/// The value [`crate::names::registry::LAST_RESULT`], as text: `1|1.4.0|1790000000|done` or
/// `1|1.4.0|1790000000|failed|5|exchange the launcher: error 32`.
///
/// The 1 is the format. The app that reads it may be older or newer than the setup that wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastResult {
    /// The version that was to be installed.
    pub version: AppVersion,
    /// Seconds since 1970.
    pub time: i64,
    /// `None`: it worked.
    pub failure: Option<Failure>,
}

/// Everything is as it was before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The step of the upgrade, with the same number as in the journal.
    pub step: u8,
    /// One line in English, for a report.
    pub reason: String,
}

const FORMAT: &str = "1";

impl fmt::Display for LastResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{FORMAT}|{}|{}|", self.version, self.time)?;
        let Some(failure) = &self.failure else {
            return f.write_str("done");
        };
        let line = failure.reason.replace(char::is_control, " ");
        write!(f, "failed|{}|{line}", failure.step)
    }
}

/// The text is not a result, or a newer setup has written it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAResult;

impl fmt::Display for NotAResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a result of setup")
    }
}

impl std::error::Error for NotAResult {}

impl FromStr for LastResult {
    type Err = NotAResult;

    fn from_str(text: &str) -> Result<Self, NotAResult> {
        let parts: Vec<_> = text.splitn(6, '|').collect();
        let (head, failure) = match parts.as_slice() {
            [head @ .., "done"] => (head, None),
            [head @ .., "failed", step, reason] => {
                let step = step.parse().map_err(|_| NotAResult)?;
                let reason = (*reason).to_owned();
                (head, Some(Failure { step, reason }))
            }
            _ => return Err(NotAResult),
        };
        let &[FORMAT, version, time] = head else {
            return Err(NotAResult);
        };
        Ok(Self {
            version: version.parse().map_err(|_| NotAResult)?,
            time: time.parse().map_err(|_| NotAResult)?,
            failure,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(failure: Option<(u8, &str)>) -> LastResult {
        LastResult {
            version: AppVersion::new("1.4.0").unwrap(),
            time: 1_790_000_000,
            failure: failure.map(|(step, reason)| Failure {
                step,
                reason: reason.to_owned(),
            }),
        }
    }

    #[test]
    fn the_app_reads_what_setup_wrote() {
        let failed = result(Some((5, "exchange the launcher: error 32 | again")));
        let text = "1|1.4.0|1790000000|failed|5|exchange the launcher: error 32 | again";
        assert_eq!(failed.to_string(), text);
        assert_eq!(text.parse(), Ok(failed));
        assert_eq!(result(None).to_string(), "1|1.4.0|1790000000|done");
        assert_eq!("1|1.4.0|1790000000|done".parse(), Ok(result(None)));
        let lines = result(Some((8, "a\r\nb\0")));
        assert!(lines.to_string().ends_with("|8|a  b "));
    }

    #[test]
    fn what_is_no_result_says_so() {
        for text in [
            "",
            "done",
            "2|1.4.0|1790000000|done",
            "1|1.4|1790000000|done",
            "1|1.4.0|soon|done",
            "1|1.4.0|1790000000|done|",
            "1|1.4.0|1790000000|failed",
            "1|1.4.0|1790000000|failed|5",
            "1|1.4.0|1790000000|failed|-1|x",
            "1|1.4.0|1790000000|x|5|x",
        ] {
            assert_eq!(text.parse::<LastResult>(), Err(NotAResult), "{text}");
        }
    }
}

//! The number of a version, as it stands in the registry and in the name of a folder.

use crate::bounded::BStr;
use std::{fmt, str::FromStr};

/// A version such as `1.4.0` or `1.5.0-beta.2`.
///
/// Programs with administrator rights make a path of it, so it is checked strictly: three numbers
/// without leading zeros, then at most one suffix of digits, lowercase letters and single dots.
/// There is one spelling for each version, also for Windows, which does not tell `RC` from `rc`.
/// Every such text is also a version for the crate `semver`, which knows the order.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AppVersion(BStr<32>);

/// The text is not a version of Tasklumen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAVersion;

impl fmt::Display for NotAVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a version number")
    }
}

impl std::error::Error for NotAVersion {}

/// What the name of the folder of a version begins with.
const FOLDER: &str = "app-";

impl AppVersion {
    pub fn new(text: &str) -> Result<Self, NotAVersion> {
        let (numbers, suffix) = match text.split_once('-') {
            Some((numbers, suffix)) => (numbers, Some(suffix)),
            None => (text, None),
        };
        let three = numbers.split('.').count() == 3 && numbers.split('.').all(is_number);
        let suffix = suffix.is_none_or(|suffix| suffix.split('.').all(is_suffix));
        if !three || !suffix {
            return Err(NotAVersion);
        }
        BStr::new(text).map(Self).map_err(|_| NotAVersion)
    }

    /// The version of the running program.
    pub fn this() -> Result<Self, NotAVersion> {
        Self::new(env!("CARGO_PKG_VERSION"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The name of its folder in `C:\Program Files\Tasklumen`.
    pub fn folder(&self) -> String {
        format!("{FOLDER}{}", self.0)
    }

    /// `None` for a folder that does not belong to a version. Windows does not tell upper from
    /// lower case, so `APP-1.4.0` is the folder too.
    pub fn of_folder(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        Self::new(name.strip_prefix(FOLDER)?).ok()
    }
}

/// Nine digits are enough for a version and always fit into 32 bits.
fn is_number(text: &str) -> bool {
    let digits = (1..=9).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
    digits && (text == "0" || !text.starts_with('0'))
}

fn is_suffix(text: &str) -> bool {
    if text.bytes().all(|b| b.is_ascii_digit()) {
        return is_number(text);
    }
    text.bytes()
        .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

impl fmt::Display for AppVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for AppVersion {
    type Err = NotAVersion;

    fn from_str(text: &str) -> Result<Self, NotAVersion> {
        Self::new(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_of_tasklumen_are_accepted() {
        for text in ["0.1.0", "1.4.0", "10.20.30", "1.5.0-beta.2", "2.0.0-rc1"] {
            let version = AppVersion::new(text).unwrap();
            assert_eq!(version.to_string(), text);
            assert_eq!(AppVersion::of_folder(&version.folder()), Some(version));
        }
        assert!(AppVersion::this().is_ok());
    }

    /// Each of these could lead a program with high rights to another folder, or be a second
    /// spelling of a version.
    #[test]
    fn everything_else_is_refused() {
        let too_long = format!("1.0.0-{}", "a".repeat(27));
        for text in [
            "",
            "1",
            "1.4",
            "1.4.0.0",
            "01.4.0",
            "1.4.00",
            "1.4.0 ",
            " 1.4.0",
            "1.4.0.",
            "1..0",
            "v1.4.0",
            "1.4.x",
            "1.4.-1",
            "+1.4.0",
            "1.4.0+build",
            "1.4.0-",
            "1.4.0-.",
            "1.4.0-beta.",
            "1.4.0-beta..2",
            "1.4.0-beta.02",
            "1.4.0-Beta",
            "1.4.0-a-b",
            r"1.4.0\..\x",
            "1.4.0/x",
            r"..\..\x",
            "1.4.0:x",
            "1.4.0\0",
            "١.٤.٠",
            "4294967296.0.0",
            &too_long,
        ] {
            assert_eq!(AppVersion::new(text), Err(NotAVersion), "{text:?}");
        }
    }

    #[test]
    fn a_folder_is_recognised_in_any_case() {
        let version = AppVersion::new("1.5.0-rc1").unwrap();
        assert_eq!(AppVersion::of_folder("App-1.5.0-RC1"), Some(version));
        for name in [
            "app-",
            "app",
            "1.5.0",
            "app-1.5",
            r"app-1.5.0\x",
            "xapp-1.5.0",
        ] {
            assert_eq!(AppVersion::of_folder(name), None, "{name}");
        }
    }
}

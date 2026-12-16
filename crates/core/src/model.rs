//! The basic types: time, identity, and values that may be missing.

use serde::{Deserialize, Serialize};
use std::{fmt, sync::Arc, time::Duration};

/// A measured value, or the reason why there is none.
///
/// A missing value is never zero. That is why this type has no `Default` and no way to fall back
/// to a number: whoever shows a value has to handle both cases.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Sig<T> {
    Value(T),
    Unavailable(Why),
}

/// Why a value is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Why {
    /// There is no second sample yet, or a self-test is running.
    NotSampledYet,
    /// This version of Windows or this hardware has no such value.
    NotSupported,
    /// Only the optional service can read it.
    NeedsService,
    /// Windows refused.
    AccessDenied,
    /// The source failed, or its value is stale or implausible.
    SourceFailed,
    /// Tasklumen stopped reading it, to save power.
    Paused,
}

impl<T> Sig<T> {
    pub fn value(&self) -> Option<&T> {
        match self {
            Sig::Value(value) => Some(value),
            Sig::Unavailable(_) => None,
        }
    }

    pub fn into_value(self) -> Option<T> {
        match self {
            Sig::Value(value) => Some(value),
            Sig::Unavailable(_) => None,
        }
    }

    pub fn why(&self) -> Option<Why> {
        match self {
            Sig::Value(_) => None,
            Sig::Unavailable(why) => Some(*why),
        }
    }

    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> Sig<U> {
        match self {
            Sig::Value(value) => Sig::Value(change(value)),
            Sig::Unavailable(why) => Sig::Unavailable(why),
        }
    }

    pub fn and_then<U>(self, next: impl FnOnce(T) -> Sig<U>) -> Sig<U> {
        match self {
            Sig::Value(value) => next(value),
            Sig::Unavailable(why) => Sig::Unavailable(why),
        }
    }

    /// A value from a source that answers with nothing when it has none.
    pub fn from_option(value: Option<T>, otherwise: Why) -> Self {
        value.map_or(Sig::Unavailable(otherwise), Sig::Value)
    }
}

/// One process. Windows reuses process numbers, so a PID alone never identifies a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProcId {
    pub pid: u32,
    /// When the process was created: 100 ns units since 1601, UTC. Zero for the two processes
    /// that are part of Windows itself, 0 (idle) and 4 (system).
    pub start: u64,
}

impl ProcId {
    /// The idle and system processes. They can be shown but never be the target of an action.
    pub fn is_part_of_windows(self) -> bool {
        matches!(self.pid, 0 | 4)
    }
}

/// An app and its processes, as a group on the screen. Valid only while this program runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GroupId(pub u32);

/// The same app across runs, for the history and for "do not record this app".
///
/// It holds no path and no user name: a package family, or the publisher and the file name.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AppKey(Arc<str>);

impl AppKey {
    pub fn of_package(family: &str) -> Self {
        Self(format!("pfn:{family}").into())
    }

    /// `publisher` is `None` when it is not known. Of a path, only the file name is kept.
    pub fn of_program(publisher: Option<&str>, file: &str) -> Self {
        let publisher = publisher
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("?");
        let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
        Self(format!("exe:{publisher}/{}", name.to_lowercase()).into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AppKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A share of the whole, from 0 to 1. For the processor the whole is the entire PC, unless the
/// signal says otherwise.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "f32")]
pub struct Ratio(f32);

impl TryFrom<f32> for Ratio {
    type Error = &'static str;

    fn try_from(share: f32) -> Result<Self, Self::Error> {
        if (0. ..=1.).contains(&share) {
            Ok(Self(share))
        } else {
            Err("a share must be between 0 and 1")
        }
    }
}

impl Ratio {
    pub const ZERO: Self = Self(0.);
    pub const FULL: Self = Self(1.);

    /// Counters that were read at slightly different moments can give a little more than the whole.
    const ROUNDING: f64 = 0.02;

    /// `None` when there is no whole to compare with, or when the part is clearly more than it:
    /// then one of the two counters is broken, and "100 %" would be an invention.
    pub fn of(part: f64, whole: f64) -> Option<Self> {
        let share = part / whole;
        (whole > 0. && whole.is_finite() && (0. ..=1. + Self::ROUNDING).contains(&share))
            .then(|| Self(share.min(1.) as f32))
    }

    pub fn get(self) -> f32 {
        self.0
    }

    pub fn percent(self) -> f32 {
        self.0 * 100.
    }
}

/// A temperature in tenths of a degree Celsius.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DeciC(pub i16);

/// Processor time in 100 ns units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Ticks(pub u64);

impl Ticks {
    /// The time that passed since `earlier`, or `None` if the counter went backwards.
    pub fn since(self, earlier: Self) -> Option<Duration> {
        Some(Duration::from_nanos(
            self.0.checked_sub(earlier.0)?.checked_mul(100)?,
        ))
    }
}

/// Milliseconds since Windows started, including the time it slept. The same clock for every
/// process on the PC, and not affected by changes of the date and time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Mono(pub u64);

impl Mono {
    /// The time that passed since `earlier`; zero if `earlier` is later.
    pub fn since(self, earlier: Self) -> Duration {
        Duration::from_millis(self.0.saturating_sub(earlier.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_value_keeps_its_reason() {
        let missing: Sig<u32> = Sig::Unavailable(Why::NeedsService);
        assert_eq!(missing.map(|n| n * 2), Sig::Unavailable(Why::NeedsService));
        assert_eq!(missing.value(), None);
        assert_eq!(missing.why(), Some(Why::NeedsService));
        assert_eq!(Sig::Value(2).map(|n| n * 2), Sig::Value(4));
        assert_eq!(
            Sig::<u8>::from_option(None, Why::SourceFailed).why(),
            Some(Why::SourceFailed)
        );
    }

    #[test]
    fn a_share_is_never_invented() {
        assert_eq!(Ratio::of(1., 4.).map(Ratio::percent), Some(25.));
        assert_eq!(Ratio::of(4.05, 4.), Some(Ratio::FULL));
        assert_eq!(Ratio::of(0., 4.), Some(Ratio::ZERO));
        for (part, whole) in [
            (1., 0.),
            (0., 0.),
            (-1., 4.),
            (f64::NAN, 4.),
            (1., f64::NAN),
            (1., f64::INFINITY),
            (f64::INFINITY, 4.),
            (4.1, 4.),
        ] {
            assert_eq!(Ratio::of(part, whole), None, "{part} of {whole}");
        }
        assert!(serde_json::from_str::<Ratio>("1.5").is_err());
    }

    #[test]
    fn an_app_key_holds_no_path_and_ignores_case() {
        assert_eq!(
            AppKey::of_program(Some(" Contoso Ltd "), "App.EXE").as_str(),
            "exe:Contoso Ltd/app.exe"
        );
        assert_eq!(
            AppKey::of_program(None, "app.exe"),
            AppKey::of_program(Some(""), r"C:\Users\someone\APP.exe")
        );
        assert_eq!(
            AppKey::of_package("Contoso.App_1234").to_string(),
            "pfn:Contoso.App_1234"
        );
    }

    #[test]
    fn counters_that_go_backwards_give_nothing() {
        assert_eq!(Ticks(30).since(Ticks(10)), Some(Duration::from_micros(2)));
        assert_eq!(Ticks(10).since(Ticks(30)), None);
        assert_eq!(Mono(5).since(Mono(9)), Duration::ZERO);
    }

    #[test]
    fn values_survive_json() {
        let id = ProcId {
            pid: 4711,
            start: 134_000_000_000_000_000,
        };
        let text = serde_json::to_string(&(id, Sig::Value(Ratio::FULL))).unwrap();
        let back: (ProcId, Sig<Ratio>) = serde_json::from_str(&text).unwrap();
        assert_eq!(back, (id, Sig::Value(Ratio::FULL)));
    }
}

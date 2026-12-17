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

impl Why {
    /// Of two reasons for one missing value, the one that tells the user more: first what can be
    /// changed, last what passes by itself.
    pub fn more_useful(self, other: Self) -> Self {
        const ORDER: [Why; 6] = [
            Why::NeedsService,
            Why::AccessDenied,
            Why::SourceFailed,
            Why::Paused,
            Why::NotSupported,
            Why::NotSampledYet,
        ];
        ORDER
            .into_iter()
            .find(|why| *why == self || *why == other)
            .unwrap_or(self)
    }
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

    pub fn as_ref(&self) -> Sig<&T> {
        match self {
            Sig::Value(value) => Sig::Value(value),
            Sig::Unavailable(why) => Sig::Unavailable(*why),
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

    /// For `?` in a function that calculates with several values.
    pub fn into_result(self) -> Result<T, Why> {
        match self {
            Sig::Value(value) => Ok(value),
            Sig::Unavailable(why) => Err(why),
        }
    }
}

impl<T> From<Result<T, Why>> for Sig<T> {
    fn from(result: Result<T, Why>) -> Self {
        result.map_or_else(Sig::Unavailable, Sig::Value)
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
/// It holds no path and no user name. It is one of:
/// - `pfn:<package family>`,
/// - `exe:<publisher or ?>/<file name in lower case>`,
/// - `svc:<service>`, or `svc:<host group>` for a host with several services.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "Arc<str>")]
pub struct AppKey(Arc<str>);

impl AppKey {
    pub fn of_package(family: &str) -> Self {
        Self(format!("pfn:{family}").into())
    }

    /// `publisher` is `None` when it is not known. Of a path, only the file name is kept.
    pub fn of_program(publisher: Option<&str>, file: &str) -> Self {
        let publisher = publisher
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.contains('\\'))
            .unwrap_or("?");
        let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
        Self(format!("exe:{publisher}/{}", name.to_lowercase()).into())
    }

    /// Windows starts a service of the type "per user" once for each user and adds a number to its
    /// name, which is another one after every sign-in. The key has to stay the same.
    pub fn of_service(name: &str, per_user: bool) -> Self {
        let stable = match name.rsplit_once('_') {
            Some((template, _)) if per_user && !template.is_empty() => template,
            _ => name,
        };
        Self(format!("svc:{stable}").into())
    }

    /// A service host that runs several services, by the name of its group, such as `netsvcs`.
    pub fn of_host_group(group: &str) -> Self {
        Self(format!("svc:{group}").into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<Arc<str>> for AppKey {
    type Error = &'static str;

    /// Reads a key from the history or the settings.
    fn try_from(text: Arc<str>) -> Result<Self, Self::Error> {
        let known = ["pfn:", "exe:", "svc:"]
            .iter()
            .filter_map(|kind| text.strip_prefix(kind))
            .any(|rest| !rest.is_empty() && !rest.contains('\\'));
        if known {
            Ok(Self(text))
        } else {
            Err("not the key of an app")
        }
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

    /// The only way from two counters to a share.
    ///
    /// Without a whole there is nothing to compare with yet. A part that is negative or clearly
    /// more than the whole means that one of the two counters is broken, and "100 %" would be an
    /// invention.
    pub fn of(part: f64, whole: f64) -> Sig<Self> {
        if whole <= 0. {
            return Sig::Unavailable(Why::NotSampledYet);
        }
        let share = part / whole;
        if whole.is_finite() && (0. ..=1. + Self::ROUNDING).contains(&share) {
            Sig::Value(Self(share.min(1.) as f32))
        } else {
            Sig::Unavailable(Why::SourceFailed)
        }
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

    pub fn plus(self, time: Duration) -> Self {
        Self(
            self.0
                .saturating_add(time.as_millis().try_into().unwrap_or(u64::MAX)),
        )
    }
}

/// The calendar clock of Windows (100 ns units since 1601, UTC) in seconds since 1970, UTC.
pub fn unix_seconds(filetime: u64) -> i64 {
    const FROM_1601_TO_1970: i64 = 11_644_473_600;
    (filetime / 10_000_000) as i64 - FROM_1601_TO_1970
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
        let add = |a: Sig<u32>, b: Sig<u32>| -> Sig<u32> {
            (|| Ok(a.into_result()? + b.into_result()?))().into()
        };
        assert_eq!(add(Sig::Value(1), Sig::Value(2)), Sig::Value(3));
        assert_eq!(add(Sig::Value(1), missing), missing);
    }

    #[test]
    fn the_reason_that_helps_most_wins_in_both_orders() {
        let pairs = [
            (Why::NeedsService, Why::AccessDenied),
            (Why::AccessDenied, Why::SourceFailed),
            (Why::NotSupported, Why::NotSampledYet),
        ];
        for (better, other) in pairs {
            assert_eq!(better.more_useful(other), better);
            assert_eq!(other.more_useful(better), better);
        }
        assert_eq!(Why::Paused.more_useful(Why::Paused), Why::Paused);
    }

    #[test]
    fn a_share_is_never_invented() {
        assert_eq!(Ratio::of(1., 4.).map(Ratio::percent), Sig::Value(25.));
        assert_eq!(Ratio::of(4.05, 4.), Sig::Value(Ratio::FULL));
        assert_eq!(Ratio::of(0., 4.), Sig::Value(Ratio::ZERO));
        for (part, whole) in [(1., 0.), (0., 0.), (1., -4.)] {
            let share = Ratio::of(part, whole);
            assert_eq!(share.why(), Some(Why::NotSampledYet), "{part} of {whole}");
        }
        for (part, whole) in [
            (-1., 4.),
            (f64::NAN, 4.),
            (1., f64::NAN),
            (1., f64::INFINITY),
            (f64::INFINITY, 4.),
            (4.1, 4.),
        ] {
            let share = Ratio::of(part, whole);
            assert_eq!(share.why(), Some(Why::SourceFailed), "{part} of {whole}");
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
    fn a_service_keeps_its_key_after_the_next_sign_in() {
        let monday = AppKey::of_service("CDPUserSvc_5a3b1", true);
        let tuesday = AppKey::of_service("CDPUserSvc_77c02", true);
        assert_eq!(monday, tuesday);
        assert_eq!(monday.as_str(), "svc:CDPUserSvc");
        assert_eq!(
            AppKey::of_service("my_service", false).as_str(),
            "svc:my_service"
        );
        assert_eq!(AppKey::of_service("_1", true).as_str(), "svc:_1");
    }

    #[test]
    fn a_stored_key_is_checked_when_it_is_read() {
        for good in ["\"pfn:a_1\"", "\"exe:?/a.exe\"", "\"svc:netsvcs\""] {
            let key: AppKey = serde_json::from_str(good).unwrap();
            assert_eq!(serde_json::to_string(&key).unwrap(), good);
        }
        for bad in [r#""""#, r#""exe:""#, r#""a.exe""#, r#""exe:?/C:\\a.exe""#] {
            assert!(serde_json::from_str::<AppKey>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn counters_that_go_backwards_give_nothing() {
        assert_eq!(Ticks(30).since(Ticks(10)), Some(Duration::from_micros(2)));
        assert_eq!(Ticks(10).since(Ticks(30)), None);
        assert_eq!(Mono(5).since(Mono(9)), Duration::ZERO);
        assert_eq!(Mono(5).plus(Duration::from_secs(1)), Mono(1005));
        assert_eq!(Mono(5).plus(Duration::MAX), Mono(u64::MAX));
    }

    #[test]
    fn the_two_calendar_clocks_agree() {
        assert_eq!(unix_seconds(116_444_736_000_000_000), 0);
        // 2024-01-01 00:00:00 UTC.
        assert_eq!(unix_seconds(133_485_408_000_000_000), 1_704_067_200);
        assert_eq!(unix_seconds(0), -11_644_473_600);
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

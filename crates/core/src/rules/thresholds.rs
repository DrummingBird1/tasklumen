//! Every limit, window and severity of the rules, in one place.

mod limits;
mod lines;

pub(super) use limits::{
    Antivirus, Calm, Disk, GB, Graphics, Growth, Hung, MB, Memory, Names, Network, Processor, Rank,
    Space, Startup, States, Throttle, Update, Work,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{error::Error, fmt};

/// A test can change one value and play every recording again.
///
/// Each value has a name with dots, such as `r03.ssd_latency_ms`: the fields on the way to it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Thresholds {
    pub(super) calm: Calm,
    pub(super) states: States,
    pub(super) names: Names,
    pub(super) rank: Rank,
    pub(super) r01: Memory,
    pub(super) r02: Processor,
    pub(super) r03: Disk,
    pub(super) r04: Throttle,
    pub(super) r05: Update,
    pub(super) r06: Antivirus,
    pub(super) r07: Growth,
    pub(super) r08: Graphics,
    pub(super) r09: Startup,
    pub(super) r10: Space,
    pub(super) r11: Network,
    pub(super) r12: Hung,
}

impl Thresholds {
    /// All values with their names.
    pub fn list(&self) -> Vec<(String, f64)> {
        let mut found = Vec::new();
        collect(&to_json(self), "", &mut found);
        found
    }

    pub fn get(&self, name: &str) -> Option<f64> {
        place(&mut to_json(self), name)?.as_f64()
    }

    pub fn set(&mut self, name: &str, value: f64) -> Result<(), UnknownThreshold> {
        let wrong = || UnknownThreshold(name.into());
        let mut all = to_json(self);
        let old = place(&mut all, name)
            .filter(|old| old.is_number())
            .ok_or_else(wrong)?;
        *old = if old.is_u64() && value >= 0. && value.fract() == 0. {
            Value::from(value as u64)
        } else {
            Value::from(value)
        };
        *self = serde_json::from_value(all).map_err(|_| wrong())?;
        Ok(())
    }
}

/// There is no threshold with this name, or it cannot have this value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownThreshold(pub String);

impl fmt::Display for UnknownThreshold {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "no threshold {} can have this value", self.0)
    }
}

impl Error for UnknownThreshold {}

fn to_json(thresholds: &Thresholds) -> Value {
    serde_json::to_value(thresholds).unwrap_or(Value::Null)
}

fn collect(value: &Value, name: &str, found: &mut Vec<(String, f64)>) {
    if let Some(number) = value.as_f64() {
        found.push((name.into(), number));
    }
    for (part, inner) in value.as_object().into_iter().flatten() {
        let dot = if name.is_empty() { "" } else { "." };
        collect(inner, &format!("{name}{dot}{part}"), found);
    }
}

fn place<'a>(value: &'a mut Value, name: &str) -> Option<&'a mut Value> {
    name.split('.')
        .try_fold(value, |value, part| value.get_mut(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_leads_to_one_value() {
        let mut all = serde_json::json!({"r03": {"ssd_latency_ms": 10.0, "hold": {"s": 15}}});
        let mut found = Vec::new();
        collect(&all, "", &mut found);
        // The order of the parts depends on how serde_json was built.
        found.sort_by(|one, other| one.0.cmp(&other.0));
        let expected = [("r03.hold.s", 15.), ("r03.ssd_latency_ms", 10.)];
        assert_eq!(found, expected.map(|(name, value)| (name.into(), value)));
        for (name, value) in expected {
            assert_eq!(place(&mut all, name).unwrap().as_f64(), Some(value));
        }
        assert!(place(&mut all, "r03.hold.t").is_none());
        assert!(place(&mut all, "").is_none());
    }

    #[test]
    fn every_listed_value_can_be_changed() {
        let before = Thresholds::default();
        for (name, value) in before.list() {
            let mut changed = before.clone();
            changed.set(&name, value + 1.).unwrap();
            let now = changed.get(&name).unwrap();
            assert!((now - value - 1.).abs() < 1e-6, "{name}: {now}");
            assert_ne!(changed, before, "{name}");
        }
        let mut same = before.clone();
        assert!(same.set("r99.nothing", 1.).is_err());
        assert_eq!(same, before);
    }
}

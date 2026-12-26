//! Connected load of fixtures: watts from the fixture type (GDTF or `gdtf.update`)
//! unless the fixture sets its own, and battery fixtures that need no mains.
//! Sums in total and per circuit (`attrs.circuit`) for the fixture list and
//! `power.report`.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::model::{Document, Object, ObjectKind};
use crate::patch;
use crate::units::Language;

/// What one fixture draws from the mains.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", content = "w", rename_all = "snake_case")]
pub enum Power {
    Watts(f64),
    /// Runs on a battery: no mains connection.
    Battery,
    /// Neither the fixture nor its type gives a value.
    Unknown,
}

/// The fixture's power: its own battery flag or watts first, then the type's.
/// `Unknown` for objects that are not fixtures.
pub fn of(doc: &Document, o: &Object) -> Power {
    let ObjectKind::Fixture { power_w, battery, .. } = &o.kind else { return Power::Unknown };
    let t = patch::fixture_type(doc, o);
    if battery.unwrap_or_else(|| t.is_some_and(|t| t.battery)) {
        return Power::Battery;
    }
    match power_w.or_else(|| t.and_then(|t| t.power_w)) {
        Some(w) if w.is_finite() && w >= 0.0 => Power::Watts(w),
        _ => Power::Unknown,
    }
}

/// Sums over some fixtures.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Sum {
    pub watts: f64,
    /// Fixtures that count (mains, with a value).
    pub fixtures: usize,
    pub battery: usize,
    pub unknown: usize,
}

impl Sum {
    pub fn add(&mut self, p: Power) {
        match p {
            Power::Watts(w) => {
                self.watts += w;
                self.fixtures += 1;
            }
            Power::Battery => self.battery += 1,
            Power::Unknown => self.unknown += 1,
        }
    }
}

/// Total and per circuit (`attrs.circuit`; fixtures without one under `""`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub total: Sum,
    pub circuits: BTreeMap<String, Sum>,
}

pub fn report<'a>(doc: &Document, fixtures: impl IntoIterator<Item = &'a Object>) -> Report {
    let mut r = Report::default();
    for o in fixtures {
        if !matches!(o.kind, ObjectKind::Fixture { .. }) {
            continue;
        }
        let p = of(doc, o);
        r.total.add(p);
        let c = o.attrs.get("circuit").map(|s| s.trim().to_owned()).unwrap_or_default();
        r.circuits.entry(c).or_default().add(p);
    }
    r
}

/// Watts for a drawing: `1.640 W` (German) / `1,640 W`, whole watts.
pub fn watts_text(lang: Language, w: f64) -> String {
    let n = w.round().max(0.0) as u64;
    let digits = n.to_string();
    let sep = match lang {
        Language::De => '.',
        Language::En => ',',
    };
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(c);
    }
    format!("{out} W")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watts_group_thousands_by_language() {
        assert_eq!(watts_text(Language::De, 1640.4), "1.640 W");
        assert_eq!(watts_text(Language::En, 1234567.0), "1,234,567 W");
        assert_eq!(watts_text(Language::De, 120.0), "120 W");
    }
}

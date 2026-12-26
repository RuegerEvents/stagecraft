//! Colour correction: CTO and CTB shift the source on the mired scale, tint
//! moves it between green and magenta.
use super::{Range, Span, dmx};
use glam::Vec3;
use stagecraft_gdtf::ChannelFunction;

/// Display white of the additive emitters, in kelvin.
pub(crate) const DAYLIGHT: f32 = 6500.;
/// Full gels (LEE 204 and 201) for functions that state only a fraction.
const FULL_CTO: f32 = 159.;
const FULL_CTB: f32 = -137.;

fn kelvin(label: &str) -> Option<f32> {
    let digits = label.trim().trim_end_matches(['K', 'k']).trim_end();
    if digits.len() == label.trim().len() {
        return None;
    }
    digits.parse().ok().filter(|k| (1000. ..=25000.).contains(k))
}

/// -1 is magenta, 0 uncorrected and 1 green.
fn tint_label(label: &str) -> Option<(f32, f32)> {
    let end = |s: &str| {
        let has = |words: &[&str]| words.iter().any(|w| s.contains(w));
        if has(&["neutral", "uncorrected", "no function", "no effect", "off"]) {
            Some(0.)
        } else if has(&["magenta", "minus"]) {
            Some(-1.)
        } else if has(&["green", "plus"]) {
            Some(1.)
        } else {
            None
        }
    };
    let label = label.to_ascii_lowercase();
    match label.split_once('>') {
        Some((a, b)) => Some((end(a)?, end(b)?)),
        None => end(&label).map(|v| (v, v)),
    }
}

/// Complete the physical values that a profile gives only as set names.
pub(super) fn prepare(range: &mut Range, f: &ChannelFunction, width: usize) {
    let label = |start: u32| f.sets.iter().find(|s| dmx(&s.dmx_from, width) == Some(start)).map_or("", |s| &s.name);
    match range.attribute.as_str() {
        "CTO" | "CTB" | "CTC" => {
            if range.from.max(range.to) < 1000. {
                for s in &mut range.sets {
                    let name = label(s.start);
                    if let Some(k) = kelvin(name) {
                        s.physical = Some((k, k));
                    } else if name.to_ascii_lowercase().starts_with("no ") {
                        s.physical = Some((0., 0.));
                    }
                }
                range.reference = DAYLIGHT;
            } else if range.attribute == "CTB" {
                range.reference = range.from.min(range.to);
            } else {
                range.reference = range.from.max(range.to);
            }
        }
        "Tint" => {
            let labels: Vec<_> = range.sets.iter().map(|s| tint_label(label(s.start))).collect();
            if !labels.is_empty() && labels.iter().all(Option::is_some) {
                for (s, physical) in range.sets.iter_mut().zip(labels) {
                    s.physical = physical;
                }
            } else if range.from.min(range.to) >= 0. {
                // Nothing names the ends. Take the default as uncorrected.
                let home = dmx(&f.default, width).unwrap_or(0).clamp(range.first, range.last);
                range.sets = vec![Span { start: home, physical: Some((0., 1.)) }];
                if home > range.first {
                    range.sets.insert(0, Span { start: range.first, physical: Some((-1., 0.)) });
                }
            }
            (range.from, range.to) = (-1., 1.);
        }
        _ => (),
    }
}

/// CTO and CTB as a shift in mired, everything else as it is.
pub(super) fn filter(range: &Range, value: f32) -> f32 {
    match range.attribute.as_str() {
        "CTO" | "CTB" if value >= 1000. => 1e6 / value - 1e6 / range.reference,
        "CTO" => value.clamp(0., 1.) * FULL_CTO,
        "CTB" => value.clamp(0., 1.) * FULL_CTB,
        _ => value,
    }
}

pub(crate) fn shifted(k: f32, mired: f32) -> f32 {
    if mired == 0. { k } else { 1e6 / (1e6 / k + mired).max(40.) }
}

/// Display estimate of full plus and minus green gels.
pub(crate) fn tint(amount: f32) -> Vec3 {
    let gel = if amount > 0. { Vec3::new(0.76, 1., 0.66) } else { Vec3::new(1., 0.68, 0.94) };
    Vec3::ONE.lerp(gel, amount.abs().min(1.))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels_name_temperatures_and_tint() {
        assert_eq!(kelvin("3200K"), Some(3200.));
        assert_eq!(kelvin("5600 K"), Some(5600.));
        assert_eq!(kelvin("Look 3200"), None);
        assert_eq!(tint_label("Magenta->Neutral"), Some((-1., 0.)));
        assert_eq!(tint_label("Minus green - > Uncorrected white"), Some((-1., 0.)));
        assert_eq!(tint_label("Neutral->Green"), Some((0., 1.)));
        assert_eq!(tint_label("Preset 4"), None);
    }
}

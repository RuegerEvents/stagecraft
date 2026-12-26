//! Distance of the sharp image. GDTF gives `Focus(n)` neither unit nor
//! direction, so its range is spread over an assumed throw.
use super::{Range, dmx};
use stagecraft_gdtf::ChannelFunction;

/// Assumed throw in mm at the lower and upper end of a focus channel.
const NEAR: f32 = 2000.;
const FAR: f32 = 30000.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Lens,
    Distance,
    /// Presets named by their distance.
    Adjust,
}

pub(crate) fn kind(attribute: &str) -> Option<Kind> {
    let rest = attribute.strip_prefix("Focus")?;
    let suffix = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    if suffix.len() == rest.len() {
        return None;
    }
    match suffix {
        "" => Some(Kind::Lens),
        "Distance" => Some(Kind::Distance),
        "Adjust" => Some(Kind::Adjust),
        _ => None,
    }
}

fn metres(label: &str) -> Option<f32> {
    let number = label.trim().strip_suffix(['m', 'M'])?.trim_end();
    number.replace(',', ".").parse().ok().filter(|m| (0.1..=200.).contains(m))
}

pub(super) fn prepare(range: &mut Range, f: &ChannelFunction, width: usize) {
    if kind(&range.attribute) == Some(Kind::Adjust) {
        for s in &mut range.sets {
            let set = f.sets.iter().find(|set| dmx(&set.dmx_from, width) == Some(s.start));
            let m = set.and_then(|set| metres(&set.name)).unwrap_or(0.);
            s.physical = Some((m, m));
        }
        (range.from, range.to) = (0., 0.);
    }
}

/// Focus attributes as a distance in mm, zero where the function sets none.
pub(super) fn distance(range: &Range, value: f32) -> f32 {
    let (lo, hi) = (range.from.min(range.to), range.from.max(range.to));
    match kind(&range.attribute) {
        Some(Kind::Lens) if hi > lo => NEAR * (FAR / NEAR).powf(((value - lo) / (hi - lo)).clamp(0., 1.)),
        Some(Kind::Lens) => 0.,
        Some(Kind::Distance | Kind::Adjust) => value * 1000.,
        None => value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attributes_and_preset_names() {
        assert!(kind("Focus1") == Some(Kind::Lens) && kind("Focus2Distance") == Some(Kind::Distance));
        assert!(kind("FocusMode").is_none() && kind("FocusReset").is_none() && kind("Focus1Fine").is_none());
        assert_eq!(
            [metres("7.5 m"), metres("10m"), metres("Manual"), metres("medium")],
            [Some(7.5), Some(10.), None, None]
        );
    }
}

//! Strobe, pulse and random shutter functions as a waveform over their cycle.

/// GDTF default for the on time of a strobe flash, in seconds.
const FLASH: f32 = 0.025;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wave {
    #[default]
    Flash,
    /// Triangle: opens and closes at the same speed.
    Pulse,
    /// Opens along a ramp and snaps shut.
    PulseOpen,
    /// Snaps open and closes along a ramp.
    PulseClose,
    Sine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pattern {
    pub wave: Wave,
    pub random: bool,
    pub burst: bool,
}

impl Pattern {
    /// Read an attribute suffix such as `RandomPulseOpen` or a label such as "Pulse open".
    fn named(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        let has = |word| name.contains(word);
        let wave = match () {
            () if has("pulse") && has("open") => Wave::PulseOpen,
            () if has("pulse") && has("clos") => Wave::PulseClose,
            () if has("pulse") => Wave::Pulse,
            () if has("sine") => Wave::Sine,
            () => Wave::Flash,
        };
        Self { wave, random: has("random"), burst: has("burst") }
    }

    pub fn label(self) -> &'static str {
        match (self.wave, self.random) {
            (Wave::Flash, false) => "strobe",
            (Wave::Flash, true) => "random strobe",
            (Wave::Pulse, false) => "pulse",
            (Wave::Pulse, true) => "random pulse",
            (Wave::PulseOpen, false) => "opening pulse",
            (Wave::PulseOpen, true) => "random opening pulse",
            (Wave::PulseClose, false) => "closing pulse",
            (Wave::PulseClose, true) => "random closing pulse",
            (Wave::Sine, _) => "sine",
        }
    }
}

/// Length of a flash.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Seconds(f32),
    /// Fraction of the cycle.
    Cycle(f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strobe {
    /// Cycles per second. At zero the shutter stays open.
    pub hz: f32,
    pub pattern: Pattern,
    pub length: Length,
    /// Channel that controls it. Zones on one channel flash together.
    pub channel: u32,
}

impl Default for Strobe {
    fn default() -> Self {
        Self { hz: 0., pattern: Pattern::default(), length: Length::Seconds(FLASH), channel: 0 }
    }
}

// SplitMix64, reduced to 0..1. Repeatable for video export.
fn chance(seed: u64, n: i64) -> f64 {
    let mut z = seed.wrapping_add((n as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z >> 11) as f64 / (1u64 << 53) as f64
}

impl Strobe {
    /// Transmission at a point in time, counted in cycles.
    pub fn level(&self, cycles: f64, seed: u64) -> f32 {
        if self.hz <= 0. {
            return 1.;
        }
        let n = cycles.floor();
        // The profile gives no group size. Show four flashes and a rest of the same length.
        if self.pattern.burst && n.rem_euclid(8.) >= 4. {
            return 0.;
        }
        let seed = seed ^ u64::from(self.channel).wrapping_mul(0x2545_f491_4f6c_dd1d);
        let random = |salt| if self.pattern.random { chance(seed ^ salt, n as i64) } else { 0. };
        let on = match (self.pattern.wave, self.length) {
            (Wave::Flash, Length::Seconds(s)) => f64::from(s * self.hz).clamp(0.02, 0.8),
            (Wave::Flash, Length::Cycle(f)) => f64::from(f).clamp(0.02, 0.98),
            _ => 1. - 0.6 * random(1),
        };
        let u = (cycles - n - random(2) * (1. - on)) / on;
        if !(0. ..1.).contains(&u) {
            return 0.;
        }
        let level = match self.pattern.wave {
            Wave::Flash => 1.,
            Wave::Pulse => 1. - (2. * u - 1.).abs(),
            Wave::PulseOpen => u,
            Wave::PulseClose => 1. - u,
            Wave::Sine => 0.5 - 0.5 * (std::f64::consts::TAU * u).cos(),
        };
        level as f32
    }

    /// Mean over a frame, so that a flash shorter than the frame still shows.
    pub fn mean(&self, from: f64, to: f64, seed: u64) -> f32 {
        if to <= from {
            return self.level(to, seed);
        }
        let n = ((to - from) * 24.).ceil().clamp(6., 48.) as u32;
        let step = (to - from) / f64::from(n);
        (0..n).map(|i| self.level(from + (f64::from(i) + 0.5) * step, seed)).sum::<f32>() / n as f32
    }
}

/// What a channel function contributes to the strobe of its geometry.
pub(crate) enum Part {
    Rate(Option<Pattern>),
    Seconds,
    Cycle,
    Mode(Pattern),
    /// The set names say which pattern applies.
    ModeByLabel,
}

pub(crate) fn part(attribute: &str) -> Option<Part> {
    if let Some(rest) = attribute.strip_prefix("Shutter") {
        let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit()).strip_prefix("Strobe")?;
        return Some(Part::Rate(Some(Pattern::named(rest))));
    }
    match attribute.strip_prefix("Strobe")? {
        "" => Some(Part::Rate(Some(Pattern::default()))),
        "Frequency" => Some(Part::Rate(None)),
        "Duration" => Some(Part::Seconds),
        CYCLE_SUFFIX => Some(Part::Cycle),
        "Mode" => Some(Part::ModeByLabel),
        // A plain shutter does not flash. There is nothing to show for it.
        "ModeShutter" => None,
        rest => rest.strip_prefix("Mode").map(|kind| Part::Mode(Pattern::named(kind))),
    }
}

const CYCLE_SUFFIX: &str = "DurationCycle";
/// Internal name of a flash length that is a fraction of the cycle.
pub(crate) const CYCLE: &str = "StrobeDurationCycle";

/// Strobe settings of one geometry before they are combined.
#[derive(Debug, Clone, Default)]
pub(crate) struct Settings {
    rate: Option<(f32, Pattern, u32)>,
    mode: Option<Pattern>,
    length: Option<Length>,
}

impl Settings {
    pub fn apply(&mut self, part: &Part, value: f32, label: Option<&str>, channel: u32) {
        match part {
            Part::Rate(pattern) if value > 0. => self.rate = Some((value, pattern.unwrap_or_default(), channel)),
            Part::Rate(_) => (),
            Part::Seconds => self.length = Some(Length::Seconds(value.max(0.))),
            Part::Cycle => self.length = Some(Length::Cycle(value)),
            Part::Mode(pattern) => self.mode = Some(*pattern),
            Part::ModeByLabel => self.mode = label.map(Pattern::named),
        }
    }

    pub fn inherit(&mut self, parent: &Self) {
        self.rate = self.rate.or(parent.rate);
        self.mode = self.mode.or(parent.mode);
        self.length = self.length.or(parent.length);
    }

    pub fn strobe(&self) -> Strobe {
        let Some((hz, pattern, channel)) = self.rate else { return Strobe::default() };
        Strobe {
            hz,
            pattern: self.mode.unwrap_or(pattern),
            length: self.length.unwrap_or(Length::Seconds(FLASH)),
            channel,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strobe(attribute: &str, hz: f32) -> Strobe {
        let Some(Part::Rate(Some(pattern))) = part(attribute) else { panic!("{attribute}") };
        Strobe { hz, pattern, ..Strobe::default() }
    }

    #[test]
    fn attributes_select_waves() {
        let levels = |name| [0.05, 0.5, 0.95].map(|c| (strobe(name, 1.).level(c, 0) * 100.).round());
        assert_eq!(levels("Shutter1StrobePulseOpen"), [5., 50., 95.]);
        assert_eq!(levels("Shutter2StrobePulseClose"), [95., 50., 5.]);
        assert_eq!(levels("Shutter1StrobePulse"), [10., 100., 10.]);
        assert_eq!(levels("Shutter1Strobe"), [0., 0., 0.]);
        assert!(part("Shutter1").is_none() && part("ShutterReset").is_none());
        assert!(strobe("Shutter1StrobeRandomBurstPulse", 1.).pattern.burst);
    }

    #[test]
    fn a_flash_lasts_25_ms_and_no_frame_misses_it() {
        for hz in [1., 5., 13.] {
            let s = strobe("Shutter1Strobe", hz);
            assert_eq!(s.level(0.02 * f64::from(hz), 0), 1.);
            assert_eq!(s.level(0.03 * f64::from(hz), 0), 0.);
            // Ten seconds at 18 fps keep the share of light.
            let step = f64::from(hz) / 18.;
            let light: f32 = (0..180).map(|i| s.mean(f64::from(i) * step, f64::from(i + 1) * step, 0)).sum();
            assert!((light / 180. - 0.025 * hz).abs() < 0.02 * hz.sqrt() / 2., "{hz} Hz: {}", light / 180.);
        }
    }

    #[test]
    fn random_flashes_repeat_per_seed_and_keep_the_rate() {
        let s = strobe("Shutter1StrobeRandom", 4.);
        let run = |seed| (0..4000).map(|i| s.level(f64::from(i) * 0.01, seed) > 0.).collect::<Vec<_>>();
        let a = run(1);
        assert_eq!(a, run(1));
        assert_ne!(a, run(2));
        assert_ne!(
            a,
            (0..4000).map(|i| Strobe { channel: 3, ..s }.level(f64::from(i) * 0.01, 1) > 0.).collect::<Vec<_>>()
        );
        assert_eq!(a.windows(2).filter(|w| !w[0] && w[1]).count(), 40);
    }

    #[test]
    fn a_separate_mode_and_length_shape_the_rate() {
        let mut cell = Settings::default();
        let mut master = Settings::default();
        master.apply(&part("StrobeFrequency").unwrap(), 2., None, 7);
        master.apply(&part("StrobeMode").unwrap(), 0., Some("Pulse close"), 8);
        cell.inherit(&master);
        assert_eq!(cell.strobe().pattern.wave, Wave::PulseClose);
        assert_eq!((cell.strobe().hz, cell.strobe().channel), (2., 7));
        let mut long = Settings::default();
        long.apply(&part("Shutter1Strobe").unwrap(), 2., None, 0);
        long.apply(&part(CYCLE).unwrap(), 0.5, None, 1);
        assert_eq!([long.strobe().level(0.49, 0), long.strobe().level(0.51, 0)], [1., 0.]);
    }
}

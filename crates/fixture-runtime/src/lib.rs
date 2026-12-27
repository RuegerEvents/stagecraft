//! Compile a GDTF mode once, then evaluate fixture-relative DMX without a window or sockets.
//! Breaks and slots in the file are one-based. Angles are degrees and positions are mm.

mod correction;
mod focus;
mod optics;
mod strobe;
use glam::{Mat4, Vec3};
pub use optics::{Facet, MASK_SIZE, Mask, Rotation, WheelSpin};
use stagecraft_gdtf::{Aim, FixtureMesh, Gdtf, GeometryKind, Lod, PatchedChannel};
pub use strobe::{Length, Pattern, Strobe, Wave};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Gate {
    channel: usize,
    low: u32,
    high: u32,
}

impl Gate {
    fn disjoint(self, other: Self) -> bool {
        self.channel == other.channel && (self.high < other.low || other.high < self.low)
    }
}

#[derive(Debug)]
struct Range {
    gate: Option<Gate>,
    first: u32,
    last: u32,
    from: f32,
    to: f32,
    attribute: String,
    slots: Vec<optics::Slot>,
    sets: Vec<Span>,
    /// Uncorrected colour temperature of a CTO or CTB function, in kelvin.
    reference: f32,
}

/// Start of a channel set, with its own physical range where it states one.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Span {
    start: u32,
    physical: Option<(f32, f32)>,
}

impl Range {
    fn value(&self, raw: u32) -> f32 {
        let next = self.sets.partition_point(|s| s.start <= raw);
        let own = next.checked_sub(1).and_then(|i| Some((self.sets[i].start.max(self.first), self.sets[i].physical?)));
        let (first, last, (from, to)) = match own {
            Some((start, physical)) => {
                let end = self.sets.get(next).map_or(self.last, |s| (s.start - 1).min(self.last));
                (start, end, physical)
            }
            None => (self.first, self.last, (self.from, self.to)),
        };
        from + (raw - first) as f32 / (last - first).max(1) as f32 * (to - from)
    }

    /// Whether every set continues the straight line of the function.
    fn straight(&self) -> bool {
        let line = |raw| {
            self.from + (raw - self.first) as f32 / (self.last - self.first).max(1) as f32 * (self.to - self.from)
        };
        let tolerance = (self.to - self.from).abs() * 0.01;
        self.sets.iter().enumerate().filter(|(_, s)| s.physical.is_some()).all(|(i, s)| {
            let end = self.sets.get(i + 1).map_or(self.last, |n| (n.start - 1).min(self.last));
            [s.start.max(self.first), end].into_iter().all(|raw| (self.value(raw) - line(raw)).abs() <= tolerance)
        })
    }
}

/// The function that a channel level selects.
struct Active<'a> {
    range: &'a Range,
    value: f32,
    slot: Option<&'a optics::Slot>,
}

#[derive(Debug)]
pub struct Channel {
    pub patch: PatchedChannel,
    pub max: u32,
    pub default: u32,
    ranges: Vec<Range>,
    parts: Vec<usize>,
}

fn max_value(bytes: usize) -> u32 {
    u32::MAX >> (8 * (4 - bytes))
}

/// GDTF DMXValue. Mirror bytes by default, zero-fill low bytes with the 's' suffix.
pub fn dmx(text: &str, width: usize) -> Option<u32> {
    if !(1..=4).contains(&width) {
        return None;
    }
    let (value, size) = text.trim().split_once('/').unwrap_or((text.trim(), "1"));
    let shift = size.ends_with(['s', 'S']);
    let size = size.trim_end_matches(['s', 'S']).parse::<usize>().ok()?;
    let value = value.parse::<u32>().ok()?;
    if !(1..=4).contains(&size) || value > max_value(size) {
        return None;
    }
    let bytes = value.to_be_bytes();
    let mut result = 0;
    for i in 0..width {
        let b = if shift && i >= size { 0 } else { bytes[4 - size + i % size] };
        result = (result << 8) | u32::from(b);
    }
    Some(result)
}

impl Channel {
    /// Mesh parts driven by this channel, after geometry reference expansion.
    pub fn drives(&self, part: usize) -> bool {
        self.parts.contains(&part)
    }

    fn slot(&self, index: usize) -> (usize, usize) {
        ((self.patch.dmx_break - 1) as usize, (self.patch.offsets[index] - 1) as usize)
    }

    pub fn read(&self, breaks: &[&[u8]]) -> Result<u32, String> {
        let mut raw = 0;
        for i in 0..self.patch.offsets.len() {
            let (b, s) = self.slot(i);
            let byte = breaks
                .get(b)
                .and_then(|v| v.get(s))
                .ok_or_else(|| format!("Missing break {}, slot {}", b + 1, s + 1))?;
            raw = (raw << 8) | u32::from(*byte);
        }
        Ok(raw)
    }

    pub fn write(&self, breaks: &mut [Vec<u8>], raw: u32) -> Result<(), String> {
        if raw > self.max {
            return Err(format!("Expected 0 to {}", self.max));
        }
        let n = self.patch.offsets.len();
        for i in 0..n {
            let (b, s) = self.slot(i);
            if breaks.get(b).and_then(|v| v.get(s)).is_none() {
                return Err("Incomplete DMX frame".into());
            }
        }
        for i in 0..n {
            let (b, s) = self.slot(i);
            breaks[b][s] = raw.to_be_bytes()[4 - n + i];
        }
        Ok(())
    }

    pub fn active_attribute(&self, raw: u32) -> &str {
        self.physical(raw).map_or(&self.patch.attribute, |p| &p.range.attribute)
    }

    /// Only expose one continuous, unambiguous physical scale.
    pub fn physical_scale(&self) -> Option<(f32, f32)> {
        let [r] = self.ranges.as_slice() else { return None };
        (r.gate.is_none()
            && r.first == 0
            && r.last == self.max
            && r.from.is_finite()
            && r.to.is_finite()
            && r.from != r.to
            && r.straight())
        .then_some((r.from, r.to))
    }

    pub fn cct_rgb_mix(&self) -> bool {
        self.ranges.len() == 1 && self.ranges[0].attribute == "CctRgbCrossfade"
    }

    /// Stationary wheel slots only, excluding shake, rotation and spin.
    pub fn gobo_slots(&self) -> impl Iterator<Item = (u32, &str)> {
        self.ranges.iter().filter(|r| matches!(r.attribute.as_str(), "Gobo1" | "Gobo2")).flat_map(|r| {
            r.slots
                .iter()
                .filter(|s| !s.name.trim().is_empty())
                .map(move |s| (s.start.clamp(r.first, r.last), s.name.as_str()))
        })
    }

    /// The same transmission mask that is projected by the renderer.
    pub fn gobo_mask(&self, raw: u32) -> Option<&Mask> {
        self.physical(raw)?.slot?.mask.as_ref()
    }

    /// Discrete colour-wheel positions, excluding wheel spin and indexing ranges.
    pub fn color_slots(&self) -> impl Iterator<Item = (u32, &str, Vec3)> {
        self.ranges.iter().filter(|r| optics::wheel(&r.attribute, "Color")).flat_map(|r| {
            r.slots
                .iter()
                .filter_map(move |s| s.color.map(|color| (s.start.clamp(r.first, r.last), s.name.as_str(), color)))
        })
    }

    /// Find a steady shutter level without passing through a strobe range.
    pub fn shutter_level(&self, open: bool) -> Option<u32> {
        let target = if open { 1. } else { 0. };
        self.ranges.iter().filter(|r| r.attribute == "Shutter1").find_map(|r| {
            let starts = r.sets.iter().map(|s| s.start.max(r.first));
            [r.first, r.last].into_iter().chain(starts).find(|&raw| raw <= r.last && r.value(raw) == target)
        })
    }

    pub fn slot_name(&self, raw: u32) -> Option<&str> {
        self.physical(raw)?.slot.map(|s| s.name.as_str()).filter(|name| !name.trim().is_empty())
    }

    fn physical(&self, raw: u32) -> Option<Active<'_>> {
        self.physical_in(raw, &[])
    }

    fn physical_in(&self, raw: u32, values: &[u32]) -> Option<Active<'_>> {
        let r = self.ranges.iter().find(|r| {
            (r.first..=r.last).contains(&raw)
                && (values.is_empty() || r.gate.is_none_or(|g| (g.low..=g.high).contains(&values[g.channel])))
        })?;
        let slot = r.slots.iter().rev().find(|s| s.start <= raw);
        let stopped = (r.attribute.ends_with("PosRotate") || r.attribute.ends_with("WheelSpin"))
            && slot.is_some_and(|s| s.name.eq_ignore_ascii_case("Stop"));
        Some(Active { range: r, value: if stopped { 0. } else { r.value(raw) }, slot })
    }
}

pub struct Runtime {
    pub mesh: FixtureMesh,
    pub channels: Vec<Channel>,
    pub warnings: Vec<String>,
    sizes: Vec<usize>,
    flux: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct Beam {
    pub part: usize,
    pub origin: Vec3,
    pub direction: Vec3,
    pub intensity: f32,
    pub angle_deg: f32,
    pub field_deg: f32,
    pub flux_lm: f32,
    pub radius_mm: f32,
    pub color: Vec3,
    pub iris: f32,
    pub strobe: Strobe,
    /// Throw in mm at which gobos and edges are sharp. None leaves them sharp everywhere.
    pub focus_mm: Option<f32>,
    pub gobo: Option<Mask>,
    pub gobo2: Option<Mask>,
    pub prism: Option<std::sync::Arc<[Facet]>>,
    /// Indexed angle and continuous speed for two gobos and the prism.
    pub rotation: [Rotation; 3],
    pub wheels: [Option<WheelSpin>; 2],
    pub frost: f32,
}

impl Beam {
    pub fn animated(&self) -> bool {
        self.strobe.hz > 0.
            || self.wheels.iter().flatten().any(|w| w.speed_dps != 0.)
            || (self.gobo.is_some() && self.rotation[0].speed_dps != 0.)
            || (self.gobo2.is_some() && self.rotation[1].speed_dps != 0.)
            || (self.prism.is_some() && self.rotation[2].speed_dps != 0.)
    }

    /// Time in seconds, supplied by the preview or console clock.
    pub fn level_at(&self, seconds: f64) -> f32 {
        self.steady_level() * self.strobe.level(seconds * f64::from(self.strobe.hz), 0)
    }

    /// Intensity with the strobe held open.
    pub fn steady_level(&self) -> f32 {
        if self.iris == 0. { 0. } else { self.intensity }
    }
}

#[derive(Debug)]
pub struct State {
    pub channels: Vec<Option<f32>>,
    pub transforms: Vec<Mat4>,
    pub beams: Vec<Beam>,
}

/// The GDTF reader supplies a per-beam default of 10,000 lm. In a pixel
/// fixture that can multiply a single missing measurement hundreds of times.
/// Keep measured photometry, including zero, and share a *fixture* estimate
/// over the remaining emitters of this mode, including instanced cells.
fn preview_flux(gdtf: &Gdtf, mesh: &FixtureMesh, warnings: &mut Vec<String>) -> Vec<f32> {
    let mut placeholders = 0;
    let f = &gdtf.fixture;
    let mut missing = Vec::new();
    let mut flux = vec![0.; mesh.parts.len()];
    let mut known = 0.;
    let mut power = 0.;
    let beams = mesh.beams();
    let cells: Vec<_> = beams
        .iter()
        .filter_map(|&i| match &mesh.parts[i].instance.kind {
            GeometryKind::Beam(b) if b.beam_type != "None" => Some((b.luminous_flux_lm, b.power_consumption_w)),
            _ => None,
        })
        .collect();
    // Others give the output of the whole head to each of its cells. Real heads stay well
    // below 100 lm/W behind their optics.
    let whole =
        cells.len() > 1 && cells.iter().all(|c| c.0 == cells[0].0 && c.0 != 10_000. && c.1 > 0. && c.0 > 100. * c.1);
    if whole {
        warnings.push(format!("Shared {} lm between {} cells that each declare it.", cells[0].0, cells.len()));
    }
    for &i in &beams {
        let part = &mesh.parts[i].instance;
        let GeometryKind::Beam(b) = &part.kind else { continue };
        if b.beam_type == "None" {
            continue;
        }
        let def = f.find_geometry(&part.definition);
        let explicit = |key: &str| def.is_some_and(|g| g.attributes.contains_key(key));
        if explicit("PowerConsumption") {
            power += b.power_consumption_w.max(0.);
        }
        // Some exporters stamp the default 10,000 lm on every low-power
        // LED cell. Treat that combination like omitted photometry.
        let placeholder = beams.len() > 1
            && b.luminous_flux_lm == 10_000.
            && explicit("PowerConsumption")
            && b.power_consumption_w > 0.
            && b.power_consumption_w < 15.;
        if placeholder && explicit("LuminousFlux") {
            placeholders += 1;
        }
        if explicit("LuminousFlux") && !placeholder {
            flux[i] = b.luminous_flux_lm.max(0.)
                / if whole && explicit("PowerConsumption") { cells.len() as f32 } else { 1. };
            known += flux[i];
        } else {
            missing.push(i);
        }
    }
    if placeholders > 0 {
        warnings.push(format!("Estimated output for {placeholders} low-power cells declaring 10,000 lm each."));
    }
    if !missing.is_empty() {
        let rated: f32 = f.physical.power_consumption.iter().map(|p| p.value_w).sum();
        let watts = if rated > 0. { rated } else { power };
        // Preview heuristic, not a conversion of electrical to measured optical power.
        let budget = if watts > 0. { (watts * 40.).min(20000.) } else { 6000. };
        let share = if known < budget { (budget - known) / missing.len() as f32 } else { budget / beams.len() as f32 };
        for i in missing {
            flux[i] = share;
        }
    }
    flux
}

impl Runtime {
    pub fn new(gdtf: &Gdtf, mode: &str) -> Result<Self, String> {
        let source = gdtf.fixture.mode(mode).ok_or_else(|| format!("Unknown mode {mode}"))?;
        let resolved = stagecraft_gdtf::dmx::resolve_mode(&gdtf.fixture, source);
        let mesh = gdtf.mesh(Some(mode), Lod::Default);
        let mut warnings: Vec<_> =
            gdtf.warnings.iter().chain(&resolved.warnings).chain(&mesh.warnings).map(ToString::to_string).collect();
        let mut masks = std::collections::HashMap::new();
        let mut sizes = Vec::new();
        let mut channels = Vec::new();
        let mut masters = std::collections::HashMap::new();
        for (index, ch) in resolved.channels.iter().enumerate() {
            masters.entry(ch.name()).and_modify(|entry| *entry = None).or_insert(Some((index, ch.offsets.len())));
        }
        for patch in resolved.channels {
            let width = patch.offsets.len();
            let b = patch.dmx_break as usize;
            if !(1..=4).contains(&width)
                || !(1..=512).contains(&b)
                || patch.offsets.iter().any(|slot| !(1..=512).contains(slot))
            {
                return Err(format!("Invalid DMX address or resolution for {}", patch.name()));
            }
            sizes.resize(sizes.len().max(b), 0);
            sizes[b - 1] = sizes[b - 1].max(*patch.offsets.iter().max().unwrap() as usize);
            let source_channel = &source.channels[patch.channel];
            let mut default = None;
            let mut ranges = Vec::new();
            for logical in &source_channel.logical_channels {
                for f in &logical.functions {
                    let is_initial = source_channel
                        .initial_function
                        .as_deref()
                        .is_some_and(|path| path.rsplit('.').next() == Some(&f.name));
                    if default.is_none() || is_initial {
                        default = dmx(&f.default, width).or(default);
                    }
                    let first = if f.dmx_from.is_empty() { Some(0) } else { dmx(&f.dmx_from, width) };
                    let Some(first) = first else {
                        warnings.push(format!("{}: invalid DMX range", patch.name()));
                        continue;
                    };
                    let attribute = if f.attribute.is_empty() { &logical.attribute } else { &f.attribute };
                    // A direct channel master selects between functions that
                    // cover the same raw range, e.g. Spikie pan travel.
                    let gate = f.mode_master.as_ref().and_then(|name| {
                        let (channel, w) = masters.get(name.trim()).copied().flatten()?;
                        let low = dmx(f.mode_from.as_deref()?, w)?;
                        let high = dmx(f.mode_to.as_deref()?, w)?;
                        (low <= high).then_some(Gate { channel, low, high })
                    });
                    let (from, to) = match (f.physical_from, f.physical_to) {
                        (Some(a), Some(b)) if a.is_finite() && b.is_finite() => (a, b),
                        _ if matches!(attribute.as_str(), "Pan" | "Tilt" | "Shutter1") => {
                            warnings.push(format!("{}: missing physical limits", patch.name()));
                            (f32::NAN, f32::NAN)
                        }
                        _ => (f.physical_from.unwrap_or(0.), f.physical_to.unwrap_or(1.)),
                    };
                    // Preserve direction for devices that describe aperture and
                    // intensity as percentages instead of fractions.
                    let mut scale = if matches!(attribute.as_str(), "Iris" | "Dimmer" | "Frost1" | "Frost2" | "Frost")
                        && from.max(to) == 100.
                    {
                        0.01
                    } else {
                        1.
                    };
                    // Some profiles encode motor speeds as signed fractions
                    // and give direction/stop only on the channel sets.
                    let motor = matches!(attribute.as_str(), "Gobo1PosRotate" | "Gobo2PosRotate" | "Prism1PosRotate");
                    if motor && from.abs().max(to.abs()) == 1. {
                        const ESTIMATE: f32 = 180.;
                        if f.sets.first().and_then(|set| dmx(&set.dmx_from, width)) == Some(first)
                            && f.sets.iter().any(|set| set.name.eq_ignore_ascii_case("Reverse"))
                        {
                            for set in &f.sets {
                                let Some(start) = dmx(&set.dmx_from, width) else { continue };
                                let name = set.name.to_ascii_lowercase();
                                let to = if name.contains("stop") || name.contains("index") {
                                    0.
                                } else if name.contains("reverse") || name.contains("ccw") {
                                    -ESTIMATE
                                } else {
                                    ESTIMATE
                                };
                                ranges.push(Range {
                                    gate,
                                    first: start,
                                    last: max_value(width),
                                    from: 0.,
                                    to,
                                    attribute: attribute.clone(),
                                    slots: vec![],
                                    sets: vec![],
                                    reference: 0.,
                                });
                            }
                            continue;
                        }
                        scale = ESTIMATE;
                    }
                    let mut sets: Vec<_> = f
                        .sets
                        .iter()
                        .filter_map(|set| {
                            let start = dmx(&set.dmx_from, width)?;
                            let stated = set.physical_from.is_some() || set.physical_to.is_some();
                            let a = set.physical_from.unwrap_or(from) * scale;
                            let b = set.physical_to.unwrap_or(to) * scale;
                            let physical = (stated && a.is_finite() && b.is_finite()).then_some((a, b));
                            Some(Span { start, physical })
                        })
                        .collect();
                    sets.sort_by_key(|s| s.start);
                    let (from, to) = (from * scale, to * scale);
                    let slots = if attribute == "StrobeMode" {
                        optics::labels(f, width)
                    } else {
                        optics::slots(gdtf, f, width, &mut masks, &mut warnings)
                    };
                    // Some fixtures declare a zero physical range but label both endpoints.
                    // Only treat a mixer as continuous if its channel sets identify them.
                    let endpoint = |label: &str, raw| {
                        f.sets
                            .iter()
                            .any(|set| set.name.eq_ignore_ascii_case(label) && dmx(&set.dmx_from, width) == Some(raw))
                    };
                    let (attribute, from, to) = if attribute == "ColorMixMode"
                        && endpoint("Full CCT", 0)
                        && endpoint("Full RGB", max_value(width))
                    {
                        ("CctRgbCrossfade".to_owned(), 0., 1.)
                    } else if attribute == "StrobeDuration" && matches!(from.max(to), 1. | 100.) {
                        // Seconds by the standard. A range of one names a share of the cycle.
                        let unit = from.max(to);
                        for s in &mut sets {
                            s.physical = s.physical.map(|(a, b)| (a / unit, b / unit));
                        }
                        (strobe::CYCLE.to_owned(), from / unit, to / unit)
                    } else {
                        (attribute.clone(), from, to)
                    };
                    let mut range =
                        Range { gate, first, last: max_value(width), from, to, attribute, slots, sets, reference: 0. };
                    correction::prepare(&mut range, f, width);
                    focus::prepare(&mut range, f, width);
                    ranges.push(range);
                }
            }
            if ranges.is_empty() && optics::linear(&patch.attribute) {
                ranges.push(Range {
                    gate: None,
                    first: 0,
                    last: max_value(width),
                    from: 0.,
                    to: 1.,
                    attribute: patch.attribute.clone(),
                    slots: vec![],
                    sets: vec![],
                    reference: 0.,
                });
                warnings.push(format!("{}: assuming a linear range", patch.name()));
            }
            ranges.sort_by_key(|r| r.first);
            let mut ambiguous = false;
            for i in 0..ranges.len() {
                let (head, tail) = ranges.split_at_mut(i + 1);
                let current = &mut head[i];
                let next = tail.iter().find(|r| !r.gate.zip(current.gate).is_some_and(|(a, b)| a.disjoint(b)));
                if let Some(next) = next {
                    if current.first == next.first {
                        ambiguous = true;
                        break;
                    }
                    current.last = next.first - 1;
                }
            }
            if ambiguous {
                warnings.push(format!("{}: overlapping channel functions are unsupported", patch.name()));
                ranges.clear();
            }
            ranges.retain(|r| r.from.is_finite() && r.to.is_finite());
            if ranges.is_empty() {
                warnings.push(format!("{}: no usable function, showing raw DMX", patch.name()));
            }
            if ranges.iter().any(|r| !optics::supported(&r.attribute)) {
                warnings.push(format!("{}: includes unsupported functions", patch.name()));
            }
            let parts: Vec<_> = mesh
                .parts
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    let part = &p.instance;
                    (part.definition.trim() == patch.source_geometry.trim()
                        && (part.name.trim() == patch.geometry.trim()
                            || part.reference.as_deref() == Some(&patch.geometry)))
                    .then_some(i)
                })
                .collect();
            if parts.is_empty() {
                warnings.push(format!("{}: geometry not found", patch.name()));
            }
            channels.push(Channel { patch, max: max_value(width), default: default.unwrap_or(0), ranges, parts });
        }
        if !resolved.virtual_channels.is_empty() {
            warnings.push("Virtual channels are not simulated".into());
        }
        let flux = preview_flux(gdtf, &mesh, &mut warnings);
        Ok(Self { mesh, channels, sizes, warnings, flux })
    }

    pub fn defaults(&self) -> Vec<Vec<u8>> {
        let mut frame: Vec<_> = self.sizes.iter().map(|n| vec![0; *n]).collect();
        for ch in &self.channels {
            ch.write(&mut frame, ch.default).expect("validated DMX offsets");
        }
        frame
    }

    /// Whether DMX moves pan and tilt. Without a channel they are set by hand.
    pub fn remote_axes(&self) -> [bool; 2] {
        ["Pan", "Tilt"].map(|axis| {
            self.channels.iter().any(|c| !c.parts.is_empty() && c.ranges.iter().any(|r| r.attribute == axis))
        })
    }

    /// Set the pan and tilt channels to these angles, as near as they reach.
    pub fn point(&self, frame: &mut [Vec<u8>], aim: Aim) {
        for (axis, angle) in [("Pan", aim.pan_deg as f32), ("Tilt", aim.tilt_deg as f32)] {
            for c in self.channels.iter().filter(|c| !c.parts.is_empty()) {
                let near = |r: &&Range| {
                    let (lo, hi) = (r.from.min(r.to), r.from.max(r.to));
                    (angle - angle.clamp(lo, hi)).abs()
                };
                let range = c
                    .ranges
                    .iter()
                    .filter(|r| r.attribute == axis && r.gate.is_none() && r.from != r.to)
                    .min_by(|a, b| near(a).total_cmp(&near(b)));
                if let Some(r) = range {
                    let k = f64::from((angle - r.from) / (r.to - r.from)).clamp(0., 1.);
                    let raw = r.first + (k * f64::from(r.last - r.first)).round() as u32;
                    c.write(frame, raw).expect("validated DMX offsets");
                }
            }
        }
    }

    pub fn evaluate(&self, breaks: &[&[u8]]) -> Result<State, String> {
        self.evaluate_aimed(breaks, Aim::default())
    }

    /// The state with the axes DMX does not move turned by hand.
    pub fn evaluate_aimed(&self, breaks: &[&[u8]], aim: Aim) -> Result<State, String> {
        let [pan, tilt] = self.remote_axes();
        let by_hand =
            Aim { pan_deg: if pan { 0. } else { aim.pan_deg }, tilt_deg: if tilt { 0. } else { aim.tilt_deg } };
        let mut pose = vec![Mat4::IDENTITY; self.mesh.parts.len()];
        let mut optics = vec![optics::Optics::default(); pose.len()];
        let mut channels = Vec::with_capacity(self.channels.len());
        let raw = self.channels.iter().map(|ch| ch.read(breaks)).collect::<Result<Vec<_>, _>>()?;
        for (index, (ch, &level)) in self.channels.iter().zip(&raw).enumerate() {
            let value = ch.physical_in(level, &raw);
            channels.push(value.as_ref().map(|a| a.value));
            if let Some(Active { range, value, slot }) = value {
                let v = focus::distance(range, correction::filter(range, value));
                for &i in &ch.parts {
                    match range.attribute.as_str() {
                        "Pan" => pose[i] *= Mat4::from_rotation_z(v.to_radians()),
                        "Tilt" => pose[i] *= Mat4::from_rotation_x(v.to_radians()),
                        attribute => optics[i].apply(attribute, v, slot, index as u32),
                    }
                }
            }
        }
        let transforms = self.mesh.aimed_transforms_with(by_hand, &|i| pose[i]);
        let mut beams = Vec::new();
        for (i, p) in self.mesh.parts.iter().enumerate() {
            if let Some(parent) = p.instance.parent {
                let (ancestors, current) = optics.split_at_mut(i);
                current[0].inherit(&ancestors[parent]);
            }
            if let GeometryKind::Beam(data) = &p.instance.kind {
                beams.push(Beam {
                    part: i,
                    origin: transforms[i].transform_point3(Vec3::ZERO),
                    direction: transforms[i].transform_vector3(Vec3::NEG_Z).normalize_or_zero(),
                    angle_deg: optics[i].zoom.unwrap_or(data.beam_angle_deg),
                    field_deg: data.field_angle_deg * optics[i].zoom.map_or(1., |z| z / data.beam_angle_deg.max(0.1)),
                    flux_lm: self.flux[i],
                    color: optics[i].emission(data.color_temperature_k),
                    frost: optics[i].frost,
                    prism: optics[i].prism.clone(),
                    rotation: optics[i].rotation,
                    wheels: optics[i].wheels.clone(),
                    gobo2: optics[i].second.clone(),
                    iris: optics[i].iris,
                    gobo: optics[i].mask.clone(),
                    strobe: optics[i].strobe.strobe(),
                    focus_mm: optics[i].preset.or(optics[i].focus),
                    radius_mm: data.beam_radius_m * 1000.,
                    intensity: if data.beam_type == "None" { 0. } else { optics[i].gain },
                });
            }
        }
        Ok(State { channels, transforms, beams })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dmx_value_width() {
        assert_eq!(dmx("128/1", 2), Some(0x8080));
        assert_eq!(dmx("128/1s", 2), Some(0x8000));
        assert_eq!(dmx("32768/2", 1), Some(128));
        assert_eq!(dmx("32768/1", 1), None);
    }
}

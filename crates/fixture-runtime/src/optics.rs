//! Evaluate optical attributes per geometry instance, then inherit master controls.
use super::{correction, dmx, focus, strobe};
use glam::{Vec2, Vec3, Vec4};
use stagecraft_gdtf::{ChannelFunction, Gdtf};
use std::{collections::HashMap, io::Cursor, sync::Arc};

pub const MASK_SIZE: u32 = 128;
pub type Mask = Arc<[u8]>;

#[derive(Debug, Clone)]
pub struct WheelSpin {
    pub masks: Arc<[Option<Mask>]>,
    pub speed_dps: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct Slot {
    pub start: u32,
    pub name: String,
    pub(crate) color: Option<Vec3>,
    pub(crate) mask: Option<Mask>,
    prism: Option<Arc<[Facet]>>,
    wheel: Option<Arc<[Option<Mask>]>>,
}

fn xy_y([x, y, l]: [f32; 3]) -> Option<Vec3> {
    if y <= 0. || !x.is_finite() || !y.is_finite() {
        return None;
    }
    if l <= 0. {
        return Some(Vec3::ZERO);
    }
    let (a, b) = (x / y, (1. - x - y) / y);
    let rgb =
        Vec3::new(3.2406 * a - 1.5372 - 0.4986 * b, -0.9689 * a + 1.8758 + 0.0415 * b, 0.0557 * a - 0.204 + 1.057 * b)
            .max(Vec3::ZERO);
    Some(rgb / rgb.max_element().max(0.001))
}

#[derive(Debug, Clone, Copy)]
pub struct Facet {
    pub offset: Vec2,
    pub rotation: f32,
    pub scale: f32,
    pub tint: Vec3,
}

fn facets(slot: &stagecraft_gdtf::WheelSlot) -> Option<Arc<[Facet]>> {
    if slot.facets.is_empty() {
        return None;
    }
    // Some profiles encode only the orientation of each wedge. Estimate
    // the spread only when the entire wheel slot lacks translations.
    let mut out: Vec<_> = slot
        .facets
        .iter()
        .take(32)
        .map(|f| {
            let m = f.rotation;
            let row = Vec2::new(m.x_axis.z, m.y_axis.z);
            let x = Vec2::new(m.x_axis.x, m.y_axis.x);
            Facet {
                offset: if row != Vec2::ZERO { row } else { m.z_axis.truncate() }.clamp_length_max(12.),
                rotation: x.y.atan2(x.x),
                scale: x.length().clamp(0.25, 4.),
                tint: f.color.and_then(xy_y).unwrap_or(Vec3::ONE),
            }
        })
        .collect();
    if out.len() > 1 && out.iter().all(|f| f.offset == Vec2::ZERO) {
        for f in &mut out {
            f.offset = Vec2::from_angle(f.rotation) * 1.55;
        }
    }
    Some(out.into())
}

// Blackbody chromaticities converted to linear display RGB. Interpolate
// between samples rather than applying a gamma-encoded tint to the light.
/// Share of linear sRGB primaries in brightness.
const LUMINANCE: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

fn temperature(k: f32) -> Vec3 {
    const ANCHORS: &[(f32, Vec3)] = &[
        (1800., Vec3::new(1., 0.207, 0.)),
        (2700., Vec3::new(1., 0.417, 0.100)),
        (3200., Vec3::new(1., 0.520, 0.194)),
        (4000., Vec3::new(1., 0.667, 0.380)),
        (5000., Vec3::new(1., 0.816, 0.624)),
        (6500., Vec3::ONE),
        (8000., Vec3::new(0.764, 0.839, 1.)),
        (10000., Vec3::new(0.609, 0.728, 1.)),
        (20000., Vec3::new(0.406, 0.563, 1.)),
    ];
    for pair in ANCHORS.windows(2) {
        let [(a, x), (b, y)] = [pair[0], pair[1]];
        if k <= b {
            return x.lerp(y, ((k - a) / (b - a)).max(0.));
        }
    }
    ANCHORS.last().unwrap().1
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Rotation {
    pub angle_deg: f32,
    pub speed_dps: f32,
    pub continuous: bool,
}

fn decode(bytes: &[u8]) -> Option<Mask> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 << 20);
    reader.limits(limits);
    let pixels = reader
        .decode()
        .ok()?
        .resize_exact(MASK_SIZE, MASK_SIZE, image::imageops::FilterType::Triangle)
        .into_luma_alpha8();
    Some(pixels.pixels().map(|p| ((p[0] as u16 * p[1] as u16) / 255) as u8).collect())
}

/// Set names of a function without a wheel.
pub(crate) fn labels(f: &ChannelFunction, width: usize) -> Vec<Slot> {
    let mut out: Vec<_> = f
        .sets
        .iter()
        .filter_map(|s| {
            let start = dmx(&s.dmx_from, width)?;
            Some(Slot { start, name: s.name.clone(), color: None, mask: None, prism: None, wheel: None })
        })
        .collect();
    out.sort_by_key(|s| s.start);
    out
}

pub(crate) fn slots(
    file: &Gdtf,
    f: &ChannelFunction,
    width: usize,
    cache: &mut HashMap<String, Option<Mask>>,
    warnings: &mut Vec<String>,
) -> Vec<Slot> {
    let Some(name) = &f.wheel else { return vec![] };
    let Some(wheel) = file.fixture.wheels.iter().find(|w| w.name.trim() == name.trim()) else {
        warnings.push(format!("Missing wheel {name}"));
        return vec![];
    };
    if f.sets.iter().any(|set| set.wheel_slot_index == Some(0)) {
        warnings.push(format!("{}: wheel slot 0 has no linked media", f.name));
    }
    let mut read_mask = |s: &stagecraft_gdtf::WheelSlot| {
        let key = s.media_file_name.as_ref()?;
        cache
            .entry(key.clone())
            .or_insert_with(|| {
                let decoded = file.archive.resource("wheels", key, &["png"]).and_then(|(_, b)| decode(b));
                if decoded.is_none() {
                    warnings.push(format!("Missing or invalid wheel image {key}"));
                }
                decoded
            })
            .clone()
    };
    let spinning = matches!(f.attribute.as_str(), "Gobo1WheelSpin" | "Gobo2WheelSpin") && wheel.slots.len() > 1;
    let images: Option<Arc<[Option<Mask>]>> = spinning.then(|| wheel.slots.iter().map(&mut read_mask).collect());
    let mut out = Vec::new();
    if spinning && f.sets.is_empty() {
        out.push(Slot { start: 0, name: String::new(), color: None, mask: None, prism: None, wheel: images.clone() });
    }
    for set in &f.sets {
        let Some(start) = dmx(&set.dmx_from, width) else { continue };
        let slot = set.wheel_slot_index.and_then(|n| n.checked_sub(1)).and_then(|i| wheel.slots.get(i as usize));
        let color = slot.and_then(|s| s.color).and_then(xy_y);
        let prism = slot.and_then(facets);
        let mask = slot.filter(|_| f.attribute.starts_with("Gobo") || f.attribute.is_empty()).and_then(&mut read_mask);
        out.push(Slot {
            start,
            name: slot.map_or_else(|| set.name.clone(), |s| s.name.clone()),
            color,
            mask,
            prism,
            wheel: images.clone(),
        });
    }
    out.sort_by_key(|s| s.start);
    out
}

#[derive(Clone)]
pub(crate) struct Optics {
    pub gain: f32,
    additive: Option<Vec4>,
    rgbw: u8,
    hsb: Option<[f32; 2]>,
    filter: Vec3,
    pub iris: f32,
    pub zoom: Option<f32>,
    pub strobe: strobe::Settings,
    /// Sharp distance in mm from the lens position, and from a preset that overrides it.
    pub focus: Option<f32>,
    pub preset: Option<f32>,
    pub mask: Option<Mask>,
    pub second: Option<Mask>,
    pub prism: Option<Arc<[Facet]>>,
    pub rotation: [Rotation; 3],
    pub wheels: [Option<WheelSpin>; 2],
    pub frost: f32,
    ctc: Option<f32>,
    /// Sum of all CTO and CTB filters in the light path, in mired.
    mired: f32,
    tint: f32,
    rgb_mix: Option<f32>,
}

impl Default for Optics {
    fn default() -> Self {
        Self {
            gain: 1.,
            additive: None,
            rgbw: 0,
            hsb: None,
            filter: Vec3::ONE,
            iris: 1.,
            zoom: None,
            strobe: strobe::Settings::default(),
            focus: None,
            preset: None,
            mask: None,
            second: None,
            prism: None,
            rotation: [Rotation::default(); 3],
            wheels: [None, None],
            frost: 0.,
            ctc: None,
            mired: 0.,
            tint: 0.,
            rgb_mix: None,
        }
    }
}

/// `prefix` and a number, however many of them a fixture has.
pub(crate) fn wheel(attr: &str, prefix: &str) -> bool {
    attr.strip_prefix(prefix).is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

pub(crate) fn linear(a: &str) -> bool {
    matches!(
        a,
        "Dimmer"
            | "CctRgbCrossfade"
            | "ColorAdd_R"
            | "ColorAdd_G"
            | "ColorAdd_B"
            | "ColorAdd_W"
            | "ColorAdd_RY"
            | "ColorAdd_WW"
            | "ColorAdd_CW"
            | "ColorAdd_UV"
            | "ColorRGB_Red"
            | "ColorRGB_Green"
            | "ColorRGB_Blue"
            | "ColorRGB_White"
            | "ColorSub_C"
            | "ColorSub_M"
            | "ColorSub_Y"
            | "Frost1"
            | "Frost"
            | "Frost2"
            | "Iris"
    )
}

pub(crate) fn supported(a: &str) -> bool {
    linear(a)
        || matches!(
            a,
            "HSB_Hue"
                | "HSB_Saturation"
                | "HSB_Brightness"
                | "Gobo1WheelSpin"
                | "Gobo2WheelSpin"
                | "Gobo1Pos"
                | "Gobo2Pos"
                | "Gobo1PosRotate"
                | "Gobo2PosRotate"
                | "Prism1"
                | "Prism1Pos"
                | "Prism1PosRotate"
                | "CTC"
                | "CTO"
                | "CTB"
                | "Tint"
                | "Pan"
                | "Tilt"
                | "Zoom"
        )
        || wheel(a, "Shutter")
        || wheel(a, "Color")
        || wheel(a, "Gobo")
        || strobe::part(a).is_some()
        || focus::kind(a).is_some()
}

impl Optics {
    pub fn apply(&mut self, attr: &str, v: f32, slot: Option<&Slot>, channel: u32) {
        let level = v.clamp(0., 1.);
        match attr {
            "Dimmer" => self.gain *= level,
            a if wheel(a, "Shutter") => self.gain *= level,
            "ColorAdd_R" | "ColorRGB_Red" | "ColorAdd_G" | "ColorRGB_Green" | "ColorAdd_B" | "ColorRGB_Blue"
            | "ColorAdd_W" | "ColorRGB_White" => {
                let i = match attr {
                    "ColorAdd_R" | "ColorRGB_Red" => 0,
                    "ColorAdd_G" | "ColorRGB_Green" => 1,
                    "ColorAdd_B" | "ColorRGB_Blue" => 2,
                    _ => 3,
                };
                self.rgbw |= 1 << i;
                self.additive.get_or_insert(Vec4::ZERO)[i] += level;
            }
            // Display approximations. UV is deliberately false-coloured so
            // an operator can see which physical cells are receiving it.
            "ColorAdd_RY" | "ColorAdd_UV" | "ColorAdd_WW" | "ColorAdd_CW" => {
                let tint = match attr {
                    "ColorAdd_RY" => Vec3::new(1., 0.35, 0.),
                    "ColorAdd_UV" => Vec3::new(0.28, 0., 1.),
                    "ColorAdd_WW" => temperature(3200.),
                    _ => temperature(8000.),
                };
                self.rgbw |= 16;
                *self.additive.get_or_insert(Vec4::ZERO) += tint.extend(0.) * level;
            }
            "HSB_Hue" => self.hsb.get_or_insert([0., 0.])[0] = v,
            "HSB_Saturation" => self.hsb.get_or_insert([0., 0.])[1] = level,
            "HSB_Brightness" => self.gain *= level,
            "CctRgbCrossfade" => self.rgb_mix = Some(level),
            "CTC" if v >= 1000. => self.ctc = Some(v),
            "CTO" | "CTB" => self.mired += v,
            "Tint" => self.tint += v,
            "Frost" | "Frost1" | "Frost2" => self.frost = self.frost.max(level),
            "Prism1" => self.prism = slot.and_then(|s| s.prism.clone()),
            "Gobo1WheelSpin" | "Gobo2WheelSpin" => {
                if let Some(masks) = slot.and_then(|s| s.wheel.clone()) {
                    self.wheels[usize::from(attr == "Gobo2WheelSpin")] = Some(WheelSpin { masks, speed_dps: v });
                }
            }
            "Gobo1Pos" => self.rotation[0].angle_deg = v,
            "Gobo2Pos" => self.rotation[1].angle_deg = v,
            "Prism1Pos" => self.rotation[2].angle_deg = v,
            "Gobo1PosRotate" => {
                self.rotation[0].speed_dps = v;
                self.rotation[0].continuous = true;
            }
            "Gobo2PosRotate" => {
                self.rotation[1].speed_dps = v;
                self.rotation[1].continuous = true;
            }
            "Prism1PosRotate" => {
                self.rotation[2].speed_dps = v;
                self.rotation[2].continuous = true;
            }
            "ColorSub_C" => self.filter.x *= 1. - level,
            "ColorSub_M" => self.filter.y *= 1. - level,
            "ColorSub_Y" => self.filter.z *= 1. - level,
            "Iris" => self.iris = level,
            "Zoom" if v > 0. => self.zoom = Some(v),
            a if wheel(a, "Color") => self.filter *= slot.and_then(|s| s.color).unwrap_or(Vec3::ONE),
            a if wheel(a, "Gobo") => {
                if let Some(mask) = slot.and_then(|s| s.mask.clone()) {
                    if a == "Gobo2" {
                        self.second = Some(mask);
                    } else {
                        self.mask = Some(mask);
                    }
                }
            }
            _ => {
                if let Some(kind) = focus::kind(attr) {
                    let distance = (v > 0.).then_some(v);
                    match kind {
                        focus::Kind::Lens => self.focus = distance.or(self.focus),
                        _ => self.preset = distance.or(self.preset),
                    }
                } else if let Some(part) = strobe::part(attr) {
                    self.strobe.apply(&part, v, slot.map(|s| s.name.as_str()), channel);
                }
            }
        }
    }

    pub fn color(&self) -> Vec3 {
        let rgb = if let Some([hue, saturation]) = self.hsb {
            let ramp = |offset: f32| ((hue / 60. + offset).rem_euclid(6.) - 3.).abs() - 1.;
            Vec3::ONE.lerp(Vec3::new(ramp(0.), ramp(4.), ramp(2.)).clamp(Vec3::ZERO, Vec3::ONE), saturation)
        } else {
            self.additive.map_or(Vec3::ONE, |c| c.truncate() + Vec3::splat(c.w))
        };
        rgb.min(Vec3::ONE) * self.filter
    }

    pub fn emission(&self, native_k: f32) -> Vec3 {
        let native = (self.additive.is_none() && self.hsb.is_none() && native_k >= 1000.).then_some(native_k);
        let shift = |k| temperature(correction::shifted(k, self.mired));
        // Lumens are rated in the lamp's own white: a tungsten lamp is not dimmer for being
        // warm. Filters and corrections do take light from there.
        let rated = native.map_or(1., |k| temperature(k).dot(LUMINANCE));
        let white = shift(self.ctc.or(native).unwrap_or(correction::DAYLIGHT)) / rated;
        let color = if let Some(mix) = self.rgb_mix {
            (white * self.filter).lerp(self.color() * shift(correction::DAYLIGHT), mix)
        } else {
            self.color() * white
        };
        color * correction::tint(self.tint)
    }

    pub fn inherit(&mut self, parent: &Self) {
        self.gain *= parent.gain;
        // An RGBW master and per-cell RGBW masks (e.g. EYE-7) must gate
        // each emitter before white is mixed into the display colour.
        if self.rgbw == 15 && parent.rgbw == 15 && parent.hsb.is_none() && self.hsb.is_none() {
            if let (Some(cell), Some(master)) = (&mut self.additive, parent.additive) {
                *cell *= master;
            }
            self.filter *= parent.filter;
        } else if self.additive.is_none() && self.hsb.is_none() && parent.hsb.is_none() {
            self.additive = parent.additive;
            self.rgbw = parent.rgbw;
            self.filter *= parent.filter;
        } else {
            self.filter *= parent.color();
        }
        self.ctc = self.ctc.or(parent.ctc);
        self.mired += parent.mired;
        self.tint += parent.tint;
        self.rgb_mix = self.rgb_mix.or(parent.rgb_mix);
        self.frost = self.frost.max(parent.frost);
        if self.prism.is_none() {
            self.prism = parent.prism.clone();
        }
        if self.second.is_none() {
            self.second = parent.second.clone();
        }
        for (w, p) in self.wheels.iter_mut().zip(&parent.wheels) {
            if w.is_none() {
                *w = p.clone();
            }
        }
        for (r, p) in self.rotation.iter_mut().zip(parent.rotation) {
            r.angle_deg += p.angle_deg;
            r.speed_dps += p.speed_dps;
            r.continuous |= p.continuous;
        }
        self.iris *= parent.iris;
        self.zoom = self.zoom.or(parent.zoom);
        self.strobe.inherit(&parent.strobe);
        self.focus = self.focus.or(parent.focus);
        self.preset = self.preset.or(parent.preset);
        if self.mask.is_none() {
            self.mask = parent.mask.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pixel_masks_gate_white_before_rgb_mixing() {
        let mut master = Optics::default();
        let mut pixel = Optics::default();
        for attr in ["ColorAdd_R", "ColorAdd_G", "ColorAdd_B", "ColorAdd_W"] {
            master.apply(attr, if attr == "ColorAdd_W" { 1. } else { 0. }, None, 0);
            pixel.apply(attr, if attr == "ColorAdd_W" { 0. } else { 1. }, None, 0);
        }
        let mut arm = Optics::default();
        arm.inherit(&master);
        pixel.inherit(&arm);
        assert_eq!(pixel.color(), Vec3::ZERO);
        assert_eq!(arm.color(), Vec3::ONE);
    }
    #[test]
    fn open_second_wheel_preserves_first_gobo() {
        let mut optics = Optics::default();
        let slot = Slot {
            start: 0,
            name: "Lines".into(),
            color: None,
            mask: Some(Arc::from([0, 255])),
            prism: None,
            wheel: None,
        };
        optics.apply("Gobo1", 0., Some(&slot), 0);
        optics.apply("Gobo2", 0., None, 0);
        assert_eq!(optics.mask, slot.mask);
    }
    #[test]
    fn hex_emitters_are_independent_and_follow_the_master() {
        for key in ["ColorAdd_RY", "ColorAdd_UV", "ColorAdd_WW", "ColorAdd_CW"] {
            let mut cell = Optics::default();
            cell.apply(key, 0., None, 0);
            assert_eq!(cell.color(), Vec3::ZERO);
            cell.apply(key, 1., None, 0);
            let mut master = Optics::default();
            master.apply("Dimmer", 0.5, None, 0);
            cell.inherit(&master);
            assert_eq!(cell.gain, 0.5);
            let c = cell.color();
            assert!(c.max_element() == 1. && c.min_element() < 1.);
            assert_eq!(c.z == 1., matches!(key, "ColorAdd_UV" | "ColorAdd_CW"));
        }
    }

    #[test]
    fn hsb_and_white_temperature() {
        let mut light = Optics::default();
        light.apply("HSB_Saturation", 1., None, 0);
        for (hue, expected) in [(0., Vec3::X), (120., Vec3::Y), (240., Vec3::Z), (360., Vec3::X)] {
            light.apply("HSB_Hue", hue, None, 0);
            assert_eq!(light.color(), expected);
        }
        let mut warm = Optics::default();
        warm.apply("CTC", 3200., None, 0);
        assert!(warm.emission(6000.).x > warm.emission(6000.).z);
        // The rated lumens arrive in any native white; a filter takes its part.
        let mut lamp = Optics::default();
        for k in [3200., 5600., 6500., 8000.] {
            assert!((lamp.emission(k).dot(LUMINANCE) - 1.).abs() < 1e-5, "{k}");
        }
        assert!(lamp.emission(3200.).x > 2. * lamp.emission(3200.).z);
        lamp.apply("ColorSub_Y", 1., None, 0);
        assert!(lamp.emission(6500.).dot(LUMINANCE) < 0.95);
    }
}

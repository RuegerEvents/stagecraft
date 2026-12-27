//! Keep individual lenses while sharing projection work within one fixture.
use super::Light;
use glam::{Vec3, Vec4};
use stagecraft_gdtf::{GeometryKind, MeshPart};

#[derive(Clone, Copy, Default)]
pub(super) struct Aperture {
    pub face: f32,
    pub half: [f32; 2],
    pub glow: bool,
    wash: bool,
}
impl Aperture {
    pub fn from_part(part: &MeshPart) -> Self {
        let GeometryKind::Beam(b) = &part.instance.kind else { return Self::default() };
        let (lo, hi) = part.mesh.as_ref().and_then(|m| m.bounds()).unwrap_or_default();
        Self {
            face: (-lo.z).max(0.) + 0.8,
            half: ((hi - lo).truncate() * 0.5).to_array(),
            glow: b.beam_type == "Glow",
            wash: matches!(b.beam_type.as_str(), "Wash" | "Rectangle"),
        }
    }
    /// Where the beam starts, in mm: the radius of a circle and how far it is swept either
    /// way along the long side, negative along the second axis. `radius` is GDTF's
    /// `BeamRadius`. A wash shines from its lens instead when that is oblong, or smaller:
    /// files give the radius of the whole head to each of its cells.
    pub fn start(self, radius: f32) -> (f32, f32) {
        let radius = radius.clamp(1., 500.);
        let [x, y] = self.half;
        let (long, short) = (x.max(y), x.min(y));
        if !self.wash || short < 1. {
            (radius, 0.)
        } else if long > short * 1.25 {
            (short, (long - short).copysign(x - y))
        } else {
            (radius.min(long), 0.)
        }
    }
    pub fn diffuse(self, angle: f32) -> bool {
        self.glow || (self.wash && angle >= 80.)
    }
}

impl Light {
    fn origin(&self) -> Vec3 {
        Vec4::from_array(self.origin_radius).truncate()
    }
    fn rgb(&self) -> Vec3 {
        Vec4::from_array(self.color_mask).truncate() * self.intensity
    }
    // A compact wash head often contains dozens of identical, parallel
    // cells. One flux-weighted cone keeps all of them on a common shadow
    // map. Independent colours, bars, split optics and narrow beams stay separate.
    pub(super) fn compact_wash(group: &[Self]) -> Option<Self> {
        if group.len() < 8 {
            return None;
        }
        let mut light = group[0];
        let axis = Vec4::from_array(light.direction_slope);
        if axis.w / light.optics[1] < 0.12 || light.aperture[2] != 0. {
            return None;
        }
        let mut sum = Vec3::ZERO;
        let mut flux = 0.;
        for cell in group {
            if cell.direction_slope != light.direction_slope
                || cell.optics[1] != light.optics[1]
                || cell.intensity != light.intensity
                || cell.color_mask != light.color_mask
                || cell.color_mask[3] >= 0.
                || cell.diffusion[1] >= 0.
                || cell.diffusion[2] != light.diffusion[2]
                || cell.right_iris[3] != 1.
                || cell.wheel[0] >= 0.
                || cell.wheel[1] >= 0.
                || cell.aperture[2] != 0.
            {
                return None;
            }
            sum += cell.origin() * cell.optics[0];
            flux += cell.optics[0];
        }
        let center = sum / flux;
        let mut radius = 0.0f32;
        for cell in group {
            let d = cell.origin() - center;
            if d.dot(axis.truncate()).abs() > 5. {
                return None;
            }
            radius = radius.max(d.length() + cell.origin_radius[3] + cell.diffusion[3].abs());
        }
        if radius > 175. {
            return None;
        }
        light.origin_radius = center.extend(radius).to_array();
        light.diffusion[3] = 0.;
        light.optics[0] = flux;
        // The individual lenses have displaced penumbras. Extend the
        // tail of the combined profile, preserving its half-power angle.
        let edge = light.optics[1].max(1.62);
        light.direction_slope[3] *= edge / light.optics[1];
        light.optics[1] = edge;
        light.optics[3] = std::f32::consts::LOG2_10.ln() / edge.ln();
        Some(light)
    }

    // Integrate emitted RGB flux rather than averaging DMX. Do not mix
    // different colours on the physical apertures or different fixtures.
    pub(super) fn merge_flood(&mut self, other: &Self) -> bool {
        if self.aperture[2] == 0.
            || self.direction_slope != other.direction_slope
            || self.color_mask[3] >= 0.
            || self.right_iris[3] != 1.
        {
            return false;
        }
        let d = self.origin().distance(other.origin());
        if d > 145. {
            return false;
        }
        let f = self.optics[0];
        let g = other.optics[0];
        let t = g / (f + g);
        let rgb = self.rgb().lerp(other.rgb(), t);
        let center = self.origin().lerp(other.origin(), t);
        let radius = (self.origin_radius[3] + d * t).max(other.origin_radius[3] + d * (1. - t));
        if radius > 180. {
            return false;
        }
        self.origin_radius = center.extend(radius).to_array();
        self.color_mask = rgb.extend(-1.).to_array();
        self.intensity = 1.;
        self.optics[0] = f + g;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytemuck::Zeroable;

    #[test]
    fn an_oblong_wash_starts_as_wide_as_its_front() {
        let lens = |half, wash| Aperture { half, wash, ..Default::default() };
        assert_eq!(lens([192.5, 71.], true).start(50.), (71., 121.5));
        assert_eq!(lens([71., 192.5], true).start(50.), (71., -121.5));
        assert_eq!(lens([112., 99.], true).start(110.), (110., 0.), "nearly round keeps the beam radius");
        assert_eq!(lens([20., 20.], true).start(85.), (20., 0.), "a cell is no larger than its lens");
        assert_eq!(lens([192.5, 71.], false).start(50.), (50., 0.), "projecting optics have one lens");
        assert_eq!(lens([0., 0.], true).start(50.), (50., 0.));
    }

    #[test]
    fn small_array_keeps_flux_and_respects_individual_programming() {
        let cell = Light {
            direction_slope: [0., 0., -1., 0.22],
            color_mask: [0.3, 0., 1., -1.],
            diffusion: [0., -1., 0., 0.],
            wheel: [-1.; 4],
            right_iris: [1., 0., 0., 1.],
            optics: [0.125, 1.1, -1., 4.],
            intensity: 1.,
            ..Light::zeroed()
        };
        let mut group = [cell; 8];
        for (i, c) in group.iter_mut().enumerate() {
            c.origin_radius = [i as f32 * 25., 0., 0., 12.];
        }
        let single = Light::compact_wash(&group).unwrap();
        assert_eq!(single.optics[0], 1.);
        assert!((single.direction_slope[3] / single.optics[1] - 0.2).abs() < 0.00001);
        group[3].color_mask[0] = 0.;
        assert!(Light::compact_wash(&group).is_none());
        group[3] = cell;
        group[3].origin_radius[0] = 1000.;
        assert!(Light::compact_wash(&group).is_none());
    }

    #[test]
    fn neighbouring_diffusers_conserve_rgb_power() {
        let flood = |x: f32, colour: Vec3, flux: f32| Light {
            origin_radius: [x, 0., 0., 20.],
            direction_slope: [0., 0., -1., 2.],
            color_mask: colour.extend(-1.).to_array(),
            intensity: 0.5,
            right_iris: [1., 0., 0., 1.],
            optics: [flux, 1., -1., 2.],
            aperture: [20., 30., 1., 0.],
            ..Light::zeroed()
        };
        let mut a = flood(0., Vec3::X, 1.);
        let b = flood(60., Vec3::Y, 2.);
        let expected = a.rgb() + 2. * b.rgb();
        assert!(a.merge_flood(&b));
        assert!(a.origin().abs_diff_eq(Vec3::X * 40., 0.001));
        assert!((a.rgb() * a.optics[0]).abs_diff_eq(expected, 1e-5));
        assert!(!a.merge_flood(&flood(400., Vec3::Z, 1.)));
        assert!(!a.merge_flood(&Light { direction_slope: [0., 1., 0., 2.], ..b }));
    }
}

//! Project wheel masks in the light's coordinate frame. A prism splits
//! projected flux, while the originating physical aperture remains unique.
use super::{Light, MASK_SIZE, Mask};
use fixture_runtime::{Facet, Rotation, Strobe};
use glam::{Vec2, Vec4};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Motion {
    phase: [f64; 3],
    last: Option<f64>,
    moving: [bool; 3],
    wheels: [f64; 2],
    wheel_last: Option<f64>,
    wheel_running: [bool; 2],
    cycles: f64,
    /// Time, seed and result of the last strobe. Several passes share a frame.
    flash: Option<(f64, u64, Strobe, f32)>,
}

impl Motion {
    /// Mean transmission since the previous frame. The phase runs on while the
    /// rate changes, and strobes that start at the same rate flash together.
    pub fn strobe(&mut self, strobe: Strobe, now: f64, seed: u64) -> f32 {
        if strobe.hz <= 0. {
            self.flash = None;
            return 1.;
        }
        let dt = match self.flash {
            Some((at, id, last, level)) if (at, id, last) == (now, seed, strobe) => return level,
            Some((at, ..)) => (now - at).clamp(0., 0.25),
            None => {
                self.cycles = now * f64::from(strobe.hz);
                0.
            }
        };
        let from = self.cycles;
        self.cycles += dt * f64::from(strobe.hz);
        let level = strobe.mean(from, self.cycles, seed);
        self.flash = Some((now, seed, strobe, level));
        level
    }

    pub fn travel(&mut self, wheels: &[Option<fixture_runtime::WheelSpin>; 2], now: f64) -> [f32; 2] {
        let dt = (now - self.wheel_last.replace(now).unwrap_or(now)).max(0.);
        std::array::from_fn(|i| {
            let Some(w) = &wheels[i] else {
                self.wheels[i] = 0.;
                self.wheel_running[i] = false;
                return 0.;
            };
            let n = w.masks.len() as f64;
            if self.wheel_running[i] {
                self.wheels[i] = (self.wheels[i] + dt * f64::from(w.speed_dps) * n / 360.).rem_euclid(n);
            }
            self.wheel_running[i] = w.speed_dps != 0.;
            self.wheels[i] as f32
        })
    }

    pub fn angles(&mut self, rotations: [Rotation; 3], now: f64) -> [f32; 3] {
        let dt = (now - self.last.replace(now).unwrap_or(now)).max(0.);
        std::array::from_fn(|i| {
            let r = rotations[i];
            if !r.continuous {
                self.phase[i] = 0.;
            } else if self.moving[i] && r.speed_dps != 0. {
                self.phase[i] = (self.phase[i] + dt * f64::from(r.speed_dps)).rem_euclid(360.);
            }
            self.moving[i] = r.speed_dps != 0.;
            (self.phase[i] as f32 + r.angle_deg).to_radians()
        })
    }
}

impl Light {
    pub fn facet(mut self, f: &Facet, angle: f32, count: usize) -> Self {
        let axis = Vec4::from_array(self.direction_slope);
        let right = Vec4::from_array(self.right_iris).truncate();
        let up = right.cross(axis.truncate());
        let offset = Vec2::from_angle(angle).rotate(f.offset);
        // Offsets are relative to the half-intensity radius at the receiver.
        let dir = (axis.truncate() + (right * offset.x + up * offset.y) * (axis.w / self.optics[1])).normalize();
        let x = (right - dir * dir.dot(right)).normalize_or_zero();
        self.direction_slope = dir.extend(axis.w * f.scale).to_array();
        self.right_iris = x.extend(self.right_iris[3]).to_array();
        self.optics[0] /= count as f32;
        let tint = Vec4::from_array(self.color_mask).truncate() * f.tint;
        self.color_mask = tint.extend(self.color_mask[3]).to_array();
        let turn = Vec2::from_angle(angle + f.rotation);
        for pair in self.rotations.as_chunks_mut::<2>().0 {
            *pair = turn.rotate(Vec2::from_array(*pair)).to_array();
        }
        self
    }
}

// Build the blur pyramid only when the projected image changes. Frost
// and rotation can then animate at a fixed texture cost per sample.
fn smaller(src: &[u8], side: usize) -> Vec<u8> {
    let mut dst = Vec::with_capacity(side * side / 4);
    for row in src.chunks_exact(side * 2) {
        for x in (0..side).step_by(2) {
            let sum =
                u16::from(row[x]) + u16::from(row[x + 1]) + u16::from(row[x + side]) + u16::from(row[x + side + 1]);
            dst.push(((sum + 2) / 4) as u8);
        }
    }
    dst
}

pub(super) fn layer(
    mask: Option<&Mask>,
    masks: &mut Vec<Mask>,
    previous: &[Mask],
    queue: &wgpu::Queue,
    atlas: &wgpu::Texture,
) -> f32 {
    let Some(mask) = mask else {
        return -1.;
    };
    if let Some(i) = masks.iter().position(|m| Arc::ptr_eq(m, mask)) {
        return i as f32;
    }
    let i = masks.len();
    if i >= 256 {
        return -1.;
    }
    if previous.get(i).is_none_or(|old| !Arc::ptr_eq(old, mask)) {
        let mut pixels = std::borrow::Cow::Borrowed(mask.as_ref());
        for level in 0..=MASK_SIZE.ilog2() {
            let side = MASK_SIZE >> level;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    origin: wgpu::Origin3d { x: 0, y: 0, z: i as u32 },
                    mip_level: level,
                    ..atlas.as_image_copy()
                },
                &pixels,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(side), rows_per_image: None },
                wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            );
            if side > 1 {
                pixels = std::borrow::Cow::Owned(smaller(&pixels, side as usize));
            }
        }
    }
    masks.push(mask.clone());
    i as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytemuck::Zeroable;
    use glam::Vec3;

    #[test]
    fn split_conserves_flux_and_turns_in_lens_space() {
        let light = Light {
            direction_slope: [0., 0., -1., 0.2],
            right_iris: [1., 0., 0., 1.],
            optics: [1., 2., -1., 2.],
            rotations: [1., 0., 1., 0.],
            ..Light::zeroed()
        };
        let f = Facet { offset: Vec2::X, rotation: 0., scale: 1., tint: Vec3::ONE };
        let child = light.facet(&f, std::f32::consts::FRAC_PI_2, 6);
        let dir = Vec4::from_array(child.direction_slope).truncate();
        assert!((child.optics[0] * 6. - light.optics[0]).abs() < 1e-5);
        assert!(dir.abs_diff_eq(Vec3::new(0., 0.1, -1.).normalize(), 1e-5));
        assert!(Vec4::from_array(child.right_iris).truncate().dot(dir).abs() < 1e-5);
        assert!((child.rotations[1] - 1.).abs() < 1e-5);
    }

    #[test]
    fn spinning_wheel_crosses_slots_in_both_directions() {
        let mut m = Motion::default();
        let wheels =
            |speed_dps| [Some(fixture_runtime::WheelSpin { masks: Arc::from([None, None, None]), speed_dps }), None];
        assert_eq!(m.travel(&wheels(120.), 0.), [0., 0.]);
        assert_eq!(m.travel(&wheels(120.), 0.5), [0.5, 0.]);
        assert_eq!(m.travel(&wheels(-120.), 1.5), [2.5, 0.]);
        assert_eq!(m.travel(&wheels(0.), 2.5), [2.5, 0.]);
    }

    #[test]
    fn strobe_phase_survives_rate_changes_and_repeated_passes() {
        let mut m = Motion::default();
        let hz = |hz| Strobe { hz, ..Strobe::default() };
        assert_eq!(m.strobe(hz(2.), 10., 0), 1.);
        let first = m.strobe(hz(2.), 10.05, 0);
        assert!(first > 0.3 && first < 0.7);
        assert_eq!(m.strobe(hz(2.), 10.05, 0), first);
        assert_eq!(m.strobe(hz(2.), 10.2, 0), 0.);
        // At absolute time the new rate would start inside a flash.
        assert_eq!(m.strobe(hz(3.), 10.21, 0), 0.);
        assert!((m.cycles - 20.43).abs() < 1e-5);
        assert_eq!(m.strobe(hz(0.), 11., 0), 1.);
    }

    #[test]
    fn reversal_is_continuous_and_blur_preserves_mean() {
        let mut m = Motion::default();
        let rot = |speed_dps| [Rotation { angle_deg: 0., continuous: true, speed_dps }; 3];
        m.angles(rot(90.), 300.);
        assert!((m.angles(rot(90.), 301.)[0].to_degrees() - 90.).abs() < 0.001);
        assert!((m.angles(rot(-90.), 301.5)[0].to_degrees() - 45.).abs() < 0.001);
        assert!((m.angles(rot(0.), 302.)[0].to_degrees() - 45.).abs() < 0.001);
        assert!((m.angles(rot(90.), 400.)[0].to_degrees() - 45.).abs() < 0.001);
        assert_eq!(m.angles([Rotation::default(); 3], 401.), [0.; 3]);
        assert_eq!(smaller(&[0, 255, 255, 0], 2), [128]);
    }
}

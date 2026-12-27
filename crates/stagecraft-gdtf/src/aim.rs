//! Turning a lamp: pan and tilt set by hand or worked out from a point it should light.
//!
//! The axes are those above the first beam in the geometry tree, so moving heads and
//! lamps focused by hand work the same way. A lamp whose GDTF has no pan axis turns on
//! its hanging point, one without any axis tips there as well.

use glam::{Mat4, Quat, Vec3};

use crate::FixtureMesh;

/// Pan about z and tilt about x, degrees; both 0 is the pose the GDTF is drawn in
/// (beam straight down). A positive tilt swings the beam towards +y, a negative one
/// towards −y, the side a GDTF shows in its front view.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Aim {
    pub pan_deg: f64,
    pub tilt_deg: f64,
}

/// How to choose between the two poses that reach the same point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// The smaller pan: a moving head works either way round.
    Nearest,
    /// Tilt towards −y only, so the body stays upright in its yoke.
    Upright,
}

impl FixtureMesh {
    /// Parts turned by pan and tilt.
    pub fn aim_axes(&self) -> (Option<usize>, Option<usize>) {
        let mut chain = Vec::new();
        let mut at = self.beams().first().copied();
        while let Some(i) = at {
            if self.parts[i].instance.kind.is_axis() {
                chain.push(i);
            }
            at = self.parts[i].instance.parent;
        }
        match chain[..] {
            [] => (None, None),
            [tilt] => (None, Some(tilt)),
            [tilt, .., pan] => (Some(pan), Some(tilt)),
        }
    }

    /// World transforms of all parts with the lamp turned.
    pub fn aimed_transforms(&self, aim: Aim) -> Vec<Mat4> {
        self.aimed_transforms_with(aim, &|_| Mat4::IDENTITY)
    }

    /// Like [`Self::aimed_transforms`], with a further turn per part, such as DMX gives.
    pub fn aimed_transforms_with(&self, aim: Aim, more: &dyn Fn(usize) -> Mat4) -> Vec<Mat4> {
        let (pan, tilt) = self.aim_axes();
        let turn = Mat4::from_rotation_z((aim.pan_deg as f32).to_radians());
        let tip = Mat4::from_rotation_x((aim.tilt_deg as f32).to_radians());
        let mut out = self.posed_transforms(&|i, _| {
            let a = if Some(i) == pan { turn } else { Mat4::IDENTITY };
            (if Some(i) == tilt { a * tip } else { a }) * more(i)
        });
        let whole = match (pan, tilt) {
            (Some(_), _) => return out,
            (None, Some(_)) => turn,
            (None, None) => turn * tip,
        };
        out.iter_mut().for_each(|t| *t = whole * *t);
        out
    }

    /// Origin and direction of the first beam, fixture frame.
    pub fn aimed_beam(&self, aim: Aim) -> Option<(Vec3, Vec3)> {
        let t = self.aimed_transforms(aim)[*self.beams().first()?];
        Some((t.transform_point3(Vec3::ZERO), t.transform_vector3(Vec3::NEG_Z).normalize_or_zero()))
    }

    /// Pan and tilt that put the first beam on `target` (fixture frame, mm), and by how
    /// many degrees it still misses. `None` without a beam or for a target in the lens.
    pub fn aim_at(&self, target: Vec3, reach: Reach) -> Option<(Aim, f64)> {
        let (pan, _) = self.aim_axes();
        let rest = self.posed_transforms(&|_, _| Mat4::IDENTITY);
        let frame = pan.map_or(Quat::IDENTITY, |i| Quat::from_mat4(&rest[i])).inverse();
        // Which way the beam swings is read off the lamp: some GDTFs turn the head in the yoke.
        let heading = |v: Vec3| f64::from(v.y.atan2(v.x).to_degrees());
        let swing = |tilt_deg| Some(heading(frame * self.aimed_beam(Aim { pan_deg: 0.0, tilt_deg })?.1));
        let (back, front) = (swing(90.0)?, swing(-90.0)?);
        let mut aim = Aim::default();
        // The lens moves with the head; a few rounds settle it.
        for _ in 0..8 {
            let (origin, _) = self.aimed_beam(aim)?;
            let d = frame * (target - origin).try_normalize()?;
            let flat = d.truncate().length();
            aim = if flat < 1e-4 {
                Aim { pan_deg: aim.pan_deg, tilt_deg: if d.z > 0.0 { 180.0 } else { 0.0 } }
            } else {
                let tilt = f64::from(flat.atan2(-d.z).to_degrees());
                let pan = |from: f64| (heading(d) - from + 180.0).rem_euclid(360.0) - 180.0;
                if reach == Reach::Upright || pan(front).abs() < pan(back).abs() {
                    Aim { pan_deg: pan(front), tilt_deg: -tilt }
                } else {
                    Aim { pan_deg: pan(back), tilt_deg: tilt }
                }
            };
        }
        let (origin, direction) = self.aimed_beam(aim)?;
        Some((aim, f64::from(direction.angle_between(target - origin).to_degrees())))
    }
}

//! Generic line array geometry in local millimetres. Profiles are for visual
//! planning only. Splay ranges describe the wedge geometry, not certified limits.
use crate::{Object, ObjectKind, Placement, geom, model::P3};
use glam::{DQuat, DVec3};
use serde::{Deserialize, Serialize};

pub const ATTR: &str = "array.spec";
pub const MAX_COUNT: usize = 32;

#[derive(Clone, Copy, Debug)]
pub struct Model {
    pub key: &'static str,
    pub name: &'static str,
    pub size: P3,
    pub max_splay: f64,
}

pub const MODELS: &[Model] = &[
    Model { key: "array8", name: "Generic 8″ array", size: [590., 360., 235.], max_splay: 12. },
    Model { key: "array10", name: "Generic 10″ array", size: [760., 455., 295.], max_splay: 10. },
    Model { key: "array12", name: "Generic 12″ array", size: [940., 540., 355.], max_splay: 8. },
];

/// Stored on one model object. Component IDs are local to the array, so
/// linked copies and revisions can reuse IDs without duplicating document IDs.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Array {
    pub model: String,
    pub flown: bool,
    /// Degrees down at the cabinet touching the frame/adapter.
    pub tilt: f64,
    /// Physical order top to bottom. Adjacent cabinet angles differ by these values.
    pub splay: Vec<f64>,
    pub cabinet_kg: Option<f64>,
    pub hardware_kg: Option<f64>,
    pub cabinets: Vec<u32>,
    pub(crate) next_id: u32,
}

impl Array {
    pub fn new(model: &str, count: usize, flown: bool) -> Option<Self> {
        if !(1..=MAX_COUNT).contains(&count) || !MODELS.iter().any(|m| m.key == model) {
            return None;
        }
        Some(Self {
            model: model.into(),
            flown,
            tilt: 0.,
            splay: vec![2.; count - 1],
            cabinet_kg: None,
            hardware_kg: None,
            cabinets: (1..=count as u32).collect(),
            next_id: count as u32 + 1,
        })
    }
    pub fn count(&self) -> usize {
        self.cabinets.len()
    }
    pub fn profile(&self) -> &'static Model {
        MODELS.iter().find(|m| m.key == self.model).unwrap_or(&MODELS[0])
    }
    pub fn hardware_name(&self) -> &'static str {
        if self.flown { "Flying frame" } else { "Stack adapter" }
    }
    pub fn hardware_height(&self) -> f64 {
        if self.flown { 165. } else { 105. }
    }
    pub(crate) fn valid(&self) -> bool {
        self.profile().key == self.model
            && (1..=MAX_COUNT).contains(&self.count())
            && self.tilt.abs() <= 90.
            && self.splay.len() + 1 == self.count()
            && self.splay.iter().all(|a| (0.0..=self.profile().max_splay).contains(a))
            && [self.cabinet_kg, self.hardware_kg].into_iter().flatten().all(|m| m.is_finite() && m > 0.)
    }
    /// Pivot about the front edge of the baffle. Start at the fixed hardware,
    /// reversing traversal (not the physical order) when stacking from below.
    pub fn poses(&self) -> Vec<Placement> {
        let [_, d, h] = self.profile().size;
        let sign = if self.flown { -1. } else { 1. };
        let mut tilt = self.tilt;
        let mut pivot = DVec3::new(0., -d * 0.5, sign * self.hardware_height());
        let mut poses = vec![Placement::default(); self.count()];
        for n in 0..self.count() {
            let i = if self.flown { n } else { self.count() - 1 - n };
            if n > 0 {
                let joint = if self.flown { i - 1 } else { i };
                tilt -= sign * self.splay.get(joint).copied().unwrap_or_default();
            }
            let rotation = DQuat::from_rotation_x(tilt.to_radians());
            let centre = pivot + rotation * DVec3::new(0., d * 0.5, sign * h * 0.5);
            poses[i] = Placement { position: centre.to_array(), rotation: [tilt, 0., 0.] };
            pivot += rotation * DVec3::Z * (sign * h);
        }
        poses
    }
    pub fn bounds(&self) -> [P3; 2] {
        let [w, d, h] = self.profile().size;
        let mut lo = DVec3::new(-w * 0.5, -d * 0.5, 0.);
        let mut hi = -lo;
        for pose in self.poses() {
            let frame = geom::placement_to_affine(&pose);
            for y in [-d * 0.5, d * 0.5] {
                for z in [-h * 0.5, h * 0.5] {
                    let p = frame.transform_point3(DVec3::new(0., y, z));
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
            }
        }
        [lo.to_array(), hi.to_array()]
    }
}
pub fn spec(o: &Object) -> Option<Array> {
    if !matches!(&o.kind,ObjectKind::Model{parts,..} if parts.is_empty()) {
        return None;
    }
    let a: Array = serde_json::from_str(o.attrs.get(ATTR)?).ok()?;
    a.valid().then_some(a)
}

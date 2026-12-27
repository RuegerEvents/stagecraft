//! Mechanical movement limits in the host's local millimetres. A document
//! hierarchy is not automatically a mechanical attachment. Known pairs are
//! constrained; other parent-child relations remain organizational.
use crate::{Document, Id, Object, ObjectKind, Placement, catalog, geom, model::P3, props};
use glam::DVec3;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Constraint {
    Rail { min: f64, max: f64 },
    Fixed,
    Surface { width: f64, depth: f64 },
}
/// The straight line along local x that a host offers to clamps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rail {
    /// First and last clamp position, local x in mm.
    pub min: f64,
    pub max: f64,
    /// Local y and z of the hanging point.
    pub across: f64,
    pub up: f64,
    /// Width of the host in plan, mm, for picking it.
    pub width: f64,
}

impl Rail {
    /// The hanging point at `along`, kept on the rail.
    pub fn at(&self, along: f64) -> P3 {
        [along.clamp(self.min, self.max), self.across, self.up]
    }
}

/// Everything fixtures and arrays hang on along a line: truss, fly bars and beams. The
/// one place that knows which kinds these are.
pub fn rail(kind: &ObjectKind) -> Option<Rail> {
    Some(match kind {
        ObjectKind::Truss { profile, length } => {
            let p = catalog::truss_profile_or_fallback(profile);
            Rail { min: 0., max: *length, across: 0., up: -p.height / 2., width: p.width }
        }
        ObjectKind::Batten { length, .. } => {
            Rail { min: -length / 2., max: length / 2., across: 0., up: -60., width: 48. }
        }
        ObjectKind::Beam { length, width, height, hang, .. } => {
            let [across, up] = hang.unwrap_or([0., -height / 2.]);
            Rail { min: 0., max: *length, across, up, width: *width }
        }
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct Mount {
    freedom: Constraint,
    across: f64,
    height: f64,
}
fn pair(child: &Object, host: &Object) -> Option<Mount> {
    let fixture = matches!(child.kind, ObjectKind::Fixture { .. });
    let array = child.attrs.contains_key(crate::array::ATTR);
    let preset = props::spec(child).map(|(p, _)| p.key);
    let imported = matches!(&child.kind,ObjectKind::Model{parts,..} if !parts.is_empty());
    let fixed = |height| Some(Mount { freedom: Constraint::Fixed, across: 0., height });
    let rail = |min, max, height| Some(Mount { freedom: Constraint::Rail { min, max }, across: 0., height });
    if let Some(r) = self::rail(&host.kind) {
        let freedom = Constraint::Rail { min: r.min, max: r.max };
        return (fixture || array).then_some(Mount { freedom, across: r.across, height: r.up });
    }
    match &host.kind {
        ObjectKind::Support { height, .. } if fixture || imported || preset.is_some_and(|p| p.starts_with("top")) => {
            fixed(*height)
        }
        ObjectKind::Platform { width, depth, height, .. } if (fixture || preset.is_some() || imported) && !array => {
            Some(Mount { freedom: Constraint::Surface { width: *width, depth: *depth }, across: 0., height: *height })
        }
        _ => {
            let (p, [w, _, h]) = props::spec(host)?;
            match p.key {
                "tbar" if fixture => rail(-w / 2., w / 2., h - 19.),
                "crank" if fixture => fixed(h),
                "sub" if array || preset == Some("pole") => fixed(h),
                "pole" if array => fixed(h),
                "tripod" | "crank" | "pole" if imported || preset.is_some_and(|p| p.starts_with("top")) => fixed(h),
                _ => None,
            }
        }
    }
}

fn current(doc: &Document, id: Id) -> Option<Mount> {
    let o = doc.objects.get(&id)?;
    let host = doc.objects.get(&o.parent?)?;
    // Unsocketed imports are aligned manually before mount.socket records the point.
    if matches!(&o.kind,ObjectKind::Model{parts,..} if !parts.is_empty()) && !o.attrs.contains_key("mount.socket") {
        return None;
    }
    pair(o, host)
}

pub fn constraint(doc: &Document, id: Id) -> Option<Constraint> {
    current(doc, id).map(|m| m.freedom)
}

/// Geometric compatibility only. This is not a hardware rating.
pub fn compatible(doc: &Document, id: Id, parent: Id) -> bool {
    let (Some(o), Some(p)) = (doc.objects.get(&id), doc.objects.get(&parent)) else { return false };
    o.sketch.is_none() && !doc.is_ancestor(id, parent) && pair(o, p).is_some()
}

pub(crate) fn socket(o: &Object) -> DVec3 {
    if !matches!(o.kind, ObjectKind::Model { .. }) || o.attrs.contains_key(crate::array::ATTR) {
        return DVec3::ZERO;
    }
    if let Some(point) = o.attrs.get("mount.socket").and_then(|v| serde_json::from_str::<P3>(v).ok()) {
        return point.into();
    }
    if let ObjectKind::Model { parts, bounds: [a, b] } = &o.kind
        && !parts.is_empty()
    {
        return DVec3::new((a[0] + b[0]) / 2., (a[1] + b[1]) / 2., a[2]);
    }
    DVec3::ZERO
}

impl Mount {
    fn apply(self, o: &Object, mut p: Placement) -> Placement {
        if (self.freedom == Constraint::Fixed || o.attrs.contains_key(crate::array::ATTR))
            && !matches!(o.kind, ObjectKind::Fixture { .. })
        {
            p.rotation[0] = 0.;
            p.rotation[1] = 0.;
        }
        let offset = geom::placement_to_affine(&p).transform_vector3(socket(o));
        let pt = DVec3::from(p.position) + offset;
        let (x, y) = match self.freedom {
            Constraint::Rail { min, max } => (pt.x.clamp(min, max), self.across),
            Constraint::Fixed => (0., 0.),
            Constraint::Surface { width, depth } => {
                (pt.x.clamp(-width / 2., width / 2.), pt.y.clamp(-depth / 2., depth / 2.))
            }
        };
        p.position = (DVec3::new(x, y, self.height) - offset).to_array();
        p
    }
}

pub(crate) fn constrain(doc: &Document, id: Id, mut p: Placement, rotate: bool) -> Placement {
    let Some(m) = current(doc, id) else { return p };
    let o = &doc.objects[&id];
    if m.freedom == Constraint::Fixed && matches!(o.kind, ObjectKind::Fixture { .. }) {
        // Keep the original inverted GDTF mounting orientation.
        p.rotation[0] = o.placement.rotation[0];
        p.rotation[1] = o.placement.rotation[1];
    }
    // Turning a fixture must never slide the clamp along the rail.
    if rotate && matches!(m.freedom, Constraint::Rail { .. }) {
        p.position = o.placement.position;
    }
    m.apply(o, p)
}

pub fn constrain_delta(doc: &Document, id: Id, delta: P3) -> P3 {
    let Some(o) = doc.objects.get(&id) else { return delta };
    let Some(parent) = o.parent.and_then(|id| geom::world(doc, id)) else { return delta };
    let mut p = o.placement;
    p.position = (DVec3::from(p.position) + parent.inverse().transform_vector3(delta.into())).to_array();
    let result = constrain(doc, id, p, false);
    parent.transform_vector3(DVec3::from(result.position) - DVec3::from(o.placement.position)).to_array()
}

pub fn warning(doc: &Document, id: Id) -> Option<&'static str> {
    let o = doc.objects.get(&id)?;
    if o.attrs.contains_key("missing_mount") {
        return Some("missing_mount");
    }
    let Some(host) = doc.objects.get(&o.parent?) else { return Some("missing_mount") };
    if let Some(m) = current(doc, id) {
        let correct = m.apply(o, o.placement);
        if DVec3::from(correct.position).distance(DVec3::from(o.placement.position)) > 0.1
            || correct.rotation != o.placement.rotation
        {
            return Some("displaced");
        }
    } else if props::spec(host).is_some()
        && pair(o, host).is_none()
        && (matches!(o.kind, ObjectKind::Fixture { .. })
            || props::spec(o).is_some()
            || o.attrs.contains_key(crate::array::ATTR))
    {
        return Some("incompatible");
    }
    None
}

pub(crate) fn refresh(doc: &mut Document, parent: Id) {
    for child in doc.children(parent) {
        let placement = constrain(doc, child, doc.objects[&child].placement, false);
        doc.objects.get_mut(&child).unwrap().placement = placement;
    }
}

pub(crate) fn rehang(doc: &mut Document, id: Id, parent: Id, along: Option<f64>) -> Result<Placement, crate::CmdError> {
    use crate::CmdError;
    if !compatible(doc, id, parent) {
        return Err(CmdError::invalid_args("unsupported attachment or circular hierarchy"));
    }
    let o = &doc.objects[&id];
    if o.attrs.contains_key(crate::array::ATTR) {
        return Err(CmdError::invalid_args("use array.rehang to change array hardware"));
    }
    let host = &doc.objects[&parent];
    let mount = pair(o, host).unwrap();
    let w = geom::world(doc, id).ok_or_else(|| CmdError::invalid("invalid placement"))?;
    let mut p = geom::local_for_world(doc, &w, Some(parent), o.layer);
    if let Some(x) = along {
        let Constraint::Rail { min, max } = mount.freedom else {
            return Err(CmdError::invalid_args("along requires a rail"));
        };
        if !(min..=max).contains(&x) {
            return Err(CmdError::invalid_args("outside rail"));
        }
        p.position[0] = x;
    }
    if matches!(o.kind, ObjectKind::Fixture { .. }) {
        p.rotation = [if matches!(mount.freedom, Constraint::Rail { .. }) { 0. } else { 180. }, 0., p.rotation[2]];
    }
    p = mount.apply(o, p);
    let o = doc.objects.get_mut(&id).unwrap();
    o.parent = Some(parent);
    o.placement = p;
    o.attrs.remove("missing_mount");
    o.attrs.remove("missing_mount_local");
    Ok(p)
}

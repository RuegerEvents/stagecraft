//! Load sums: what each object weighs and what hangs on it. Sums only; how a load
//! splits between several hoists under one truss is not worked out here.
//!
//! Own weight comes from the catalogue (truss kg/m, node kg, platform kg/m²), from the
//! object (fixture `weight_kg`, hoist, support, batten kg/m) or from fabric weights
//! per m² of cloth. Everything attached counts towards its parent, all the way up.

use serde::Serialize;

use crate::catalog;
use crate::model::{Document, Id, Object, ObjectKind};

/// Stage velour for curtains, kg per m² of cloth.
pub const VELOUR_KG_M2: f64 = 0.55;
/// Molton for legs and borders, kg per m² of cloth.
pub const MOLTON_KG_M2: f64 = 0.32;

/// The object's own weight in kg (nothing attached). `None` for objects without a
/// weight yet.
pub fn own_weight(o: &Object) -> Option<f64> {
    let m = |mm: f64| mm / 1000.0;
    Some(match &o.kind {
        ObjectKind::Truss { length, profile } => catalog::truss_profile(profile)?.kg_per_m * m(*length),
        ObjectKind::TrussNode { profile, .. } => catalog::truss_profile(profile)?.node_weight(),
        ObjectKind::Fixture { weight_kg, .. } => return *weight_kg,
        ObjectKind::Model { .. } => {
            if let Some(a) = crate::array::spec(o) {
                return Some(a.hardware_kg? + a.cabinet_kg? * a.count() as f64);
            }
            return o.attrs.get("weight_kg")?.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.);
        }
        ObjectKind::Batten { length, kg_per_m, .. } => kg_per_m * m(*length),
        ObjectKind::Curtain { width, height, fullness, .. } => {
            m(*width) * (1.0 + fullness / 100.0) * m(*height) * VELOUR_KG_M2
        }
        ObjectKind::Masking { width, height, fullness, .. } => {
            m(*width) * (1.0 + fullness / 100.0) * m(*height) * MOLTON_KG_M2
        }
        ObjectKind::Platform { width, depth, system, .. } => {
            let per = system
                .as_deref()
                .and_then(catalog::platform_system)
                .or_else(|| catalog::platform_system("Generic"))
                .map_or(25.0, |s| s.kg_per_m2);
            m(*width) * m(*depth) * per
        }
        ObjectKind::Support { weight_kg, .. } | ObjectKind::Hoist { weight_kg, .. } => *weight_kg,
        _ => 0.0,
    })
}

/// Origin of the configured mass, not a verification of the supplied value.
/// Fixture masses may have come from GDTF or from a planner's override.
pub fn source(o: &Object) -> &'static str {
    if crate::array::spec(o).is_some() {
        return "array";
    }
    if own_weight(o).is_none() {
        return "unknown";
    }
    match o.kind {
        ObjectKind::Truss { .. } | ObjectKind::TrussNode { .. } | ObjectKind::Platform { .. } => "catalog",
        ObjectKind::Model { .. } => "model",
        ObjectKind::Fixture { .. } => "fixture",
        ObjectKind::Curtain { .. } | ObjectKind::Masking { .. } => "fabric",
        ObjectKind::TrussRun { .. } => "assembly",
        _ => "object",
    }
}

/// Weight of one object and everything below it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Load {
    /// The object itself, kg.
    pub own_kg: f64,
    /// Everything attached to it (children, their children …), kg.
    pub attached_kg: f64,
    /// Components in the subtree without a weight; the sums leave them out.
    pub unknown: usize,
}

impl Load {
    pub fn total_kg(&self) -> f64 {
        self.own_kg + self.attached_kg
    }
}

/// Known own mass and count of missing component masses. Partial array masses
/// remain in the subtotal even when a frame or cabinet mass is unavailable.
fn mass(o: &Object) -> (f64, usize) {
    if let Some(array) = crate::array::spec(o) {
        let n = array.count();
        return (
            array.cabinet_kg.unwrap_or_default() * n as f64 + array.hardware_kg.unwrap_or_default(),
            usize::from(array.cabinet_kg.is_none()) * n + usize::from(array.hardware_kg.is_none()),
        );
    }
    let own = own_weight(o);
    (own.unwrap_or_default(), usize::from(own.is_none()))
}

/// The direct attachment station of a complete branch. These are masses,
/// never support reactions. Along is measured in the host's local X direction.
#[derive(Clone, Debug, Serialize)]
pub struct PointLoad {
    pub source: &'static str,
    pub mount_warning: Option<&'static str>,
    pub id: Id,
    pub name: String,
    pub position: [f64; 3],
    pub along_mm: f64,
    pub known_kg: f64,
    pub unknown: usize,
}

/// Index children once when annotating many members in one plan.
pub struct Index<'a> {
    doc: &'a Document,
    children: std::collections::BTreeMap<Id, Vec<Id>>,
}
impl<'a> Index<'a> {
    pub fn new(doc: &'a Document) -> Self {
        let mut children = std::collections::BTreeMap::<Id, Vec<Id>>::new();
        for o in doc.objects.values() {
            if let Some(parent) = o.parent {
                children.entry(parent).or_default().push(o.id);
            }
        }
        Self { doc, children }
    }
    fn children(&self, id: Id) -> &[Id] {
        self.children.get(&id).map_or(&[], Vec::as_slice)
    }
    pub fn own(&self, id: Id) -> (f64, usize) {
        self.doc.objects.get(&id).map_or((0., 1), mass)
    }
    /// Attachment position in the parent coordinate system, including the socket.
    pub fn station(&self, id: Id) -> [f64; 3] {
        let o = &self.doc.objects[&id];
        crate::geom::placement_to_affine(&o.placement).transform_point3(crate::mounts::socket(o)).to_array()
    }
    pub fn load(&self, id: Id) -> Load {
        let run = self.doc.objects.get(&id).is_some_and(|o| matches!(o.kind, ObjectKind::TrussRun { .. }));
        let mut l = Load::default();
        let mut stack = vec![id];
        while let Some(key) = stack.pop() {
            let Some(o) = self.doc.objects.get(&key) else { continue };
            let (kg, missing) = mass(o);
            l.unknown += missing;
            if key == id
                || (run
                    && o.parent == Some(id)
                    && matches!(o.kind, ObjectKind::Truss { .. } | ObjectKind::TrussNode { .. }))
            {
                l.own_kg += kg;
            } else {
                l.attached_kg += kg;
            }
            stack.extend_from_slice(self.children(key));
        }
        l
    }
    pub fn positions(&self, id: Id) -> Vec<PointLoad> {
        let Some(world) = crate::geom::world(self.doc, id) else { return vec![] };
        let mut points = Vec::new();
        for &child in self.children(id) {
            let o = &self.doc.objects[&child];
            let local = glam::DVec3::from(self.station(child));
            let load = self.load(child);
            points.push(PointLoad {
                source: source(o),
                mount_warning: crate::mounts::warning(self.doc, child),
                id: child,
                name: o.name.clone(),
                position: world.transform_point3(local).to_array(),
                along_mm: local.x,
                known_kg: load.total_kg(),
                unknown: load.unknown,
            });
        }
        points.sort_by(|a, b| a.along_mm.total_cmp(&b.along_mm));
        points
    }
}
pub fn positions(doc: &Document, id: Id) -> Vec<PointLoad> {
    Index::new(doc).positions(id)
}
pub fn load_of(doc: &Document, id: Id) -> Load {
    Index::new(doc).load(id)
}

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub source: &'static str,
    pub id: Id,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: &'static str,
    /// Batten number, for battens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    pub own_kg: f64,
    pub attached_kg: f64,
    pub total_kg: f64,
    pub unknown_weights: usize,
    pub positions: Vec<PointLoad>,
    /// Batten max load or hoist capacity, kg.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit_kg: Option<f64>,
    /// The payload (attached) is above the limit.
    pub over: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub trusses: Vec<Row>,
    pub runs: Vec<Row>,
    pub battens: Vec<Row>,
    /// Building beams; their own weight is the building's and counts as 0.
    pub beams: Vec<Row>,
    pub hoists: Vec<Row>,
    /// Stands, subs and supports. Rows describe complete branches and overlap
    /// with their children, so adding them would double-count the same mass.
    pub supports: Vec<Row>,
    /// Component subtotals for flown, stacked and free-standing line arrays.
    pub arrays: Vec<Row>,
    /// Free models and fixtures without a support.
    pub freestanding: Vec<Row>,
    /// Everything suspended: subtrees of battens and hoists, plus truss and runs that
    /// hang on neither, kg.
    pub suspended_kg: f64,
    pub suspended_unknown: usize,
}

fn row(o: &Object, index: &Index, limit: Option<f64>) -> Row {
    let l = index.load(o.id);
    let r = |x: f64| (x * 10.0).round() / 10.0;
    Row {
        source: source(o),
        id: o.id,
        name: o.name.clone(),
        kind: o.kind.type_name(),
        number: match o.kind {
            ObjectKind::Batten { number, .. } => Some(number),
            _ => None,
        },
        own_kg: r(l.own_kg),
        attached_kg: r(l.attached_kg),
        total_kg: r(l.total_kg()),
        unknown_weights: l.unknown,
        positions: index.positions(o.id),
        limit_kg: limit,
        over: limit.is_some_and(|m| l.attached_kg > m + 1e-9),
    }
}

/// Weight per truss piece, per run, per batten and per hoist. `only` limits the rows
/// to those objects (an empty slice means all).
pub fn report(doc: &Document, only: &[Id]) -> Report {
    let mut rep = Report::default();
    let index = Index::new(doc);
    let wanted = |id: &Id| only.is_empty() || only.contains(id);
    for o in doc.objects.values().filter(|o| wanted(&o.id)) {
        match &o.kind {
            ObjectKind::Truss { .. } => rep.trusses.push(row(o, &index, None)),
            ObjectKind::TrussRun { .. } => rep.runs.push(row(o, &index, None)),
            ObjectKind::Batten { max_load, .. } => rep.battens.push(row(o, &index, Some(*max_load))),
            ObjectKind::Beam { max_load, .. } => rep.beams.push(row(o, &index, *max_load)),
            ObjectKind::Support { .. } => rep.supports.push(row(o, &index, None)),
            ObjectKind::Model { .. } if crate::array::spec(o).is_some() => rep.arrays.push(row(o, &index, None)),
            ObjectKind::Model { .. }
                if crate::props::spec(o).is_some_and(|(p, _)| p.category == "Stands" || p.key == "sub") =>
            {
                rep.supports.push(row(o, &index, None))
            }
            ObjectKind::Model { .. } | ObjectKind::Fixture { .. } if o.parent.is_none() => {
                rep.freestanding.push(row(o, &index, None))
            }
            ObjectKind::Hoist { capacity_kg, .. } => {
                rep.hoists.push(row(o, &index, Some(*capacity_kg)));
            }
            _ => {}
        }
    }
    rep.battens.sort_by_key(|r| r.number);
    // Suspended: tops of hanging things, counted once.
    let hangs = |o: &Object| {
        matches!(
            o.kind,
            ObjectKind::Batten { .. }
                | ObjectKind::Beam { .. }
                | ObjectKind::Hoist { .. }
                | ObjectKind::TrussRun { .. }
                | ObjectKind::Truss { .. }
        )
    };
    let mut total = 0.0;
    for o in doc.objects.values().filter(|o| hangs(o)) {
        let above_hangs = {
            let mut cur = o.parent;
            let mut found = false;
            while let Some(p) = cur.and_then(|p| doc.objects.get(&p)) {
                // Under something that hangs (counted there) or standing on a support.
                if hangs(p)
                    || matches!(p.kind, ObjectKind::Support { .. } | ObjectKind::Platform { .. })
                    || crate::props::spec(p).is_some_and(|(kind, _)| kind.category == "Stands" || kind.key == "sub")
                {
                    found = true;
                    break;
                }
                cur = p.parent;
            }
            found
        };
        if !above_hangs {
            let load = index.load(o.id);
            total += load.total_kg();
            rep.suspended_unknown += load.unknown;
        }
    }
    rep.suspended_kg = (total * 10.0).round() / 10.0;
    rep
}

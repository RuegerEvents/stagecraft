//! Selection: bounds, hit tests and box selection on plan primitives.

use stagecraft_core::model::P2;
use stagecraft_core::mounts::{self, Rail};
use stagecraft_core::{Document, Id, Object, ObjectKind};

use crate::{Bounds, PlanPrim, PlanStyle, math, plan};

/// The box around a set of primitives.
pub fn bounds(prims: &[PlanPrim]) -> Bounds {
    prims.iter().fold(Bounds::EMPTY, |b, p| b.union(&p.extent()))
}

pub fn object_bounds(doc: &Document, obj: &Object, style: &PlanStyle) -> Bounds {
    bounds(&plan(doc, obj, style))
}

/// The box around several objects; empty if none has geometry.
pub fn objects_bounds(doc: &Document, ids: impl IntoIterator<Item = Id>, style: &PlanStyle) -> Bounds {
    ids.into_iter()
        .filter_map(|id| doc.objects.get(&id))
        .fold(Bounds::EMPTY, |b, o| b.union(&object_bounds(doc, o, style)))
}

/// The plan's drawing order, back to front: by [`rank`] (floors before platforms
/// before fixtures), then lower objects before higher ones, so a step or a gallery
/// drawn over another floor stays visible, then by id.
pub fn back_to_front<'a>(doc: &Document, objs: impl IntoIterator<Item = &'a Object>) -> Vec<Id> {
    let mut v: Vec<(u8, f64, Id)> = objs
        .into_iter()
        .map(|o| {
            let z = stagecraft_core::geom::world(doc, o.id).map_or(0.0, |w| w.translation.z);
            (rank(&o.kind), z, o.id)
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    v.into_iter().map(|x| x.2).collect()
}

/// Which object wins when several are under the pointer: small things on top.
/// Platforms sit on floors; ceilings come last. The canvas draws in the reverse order.
pub fn rank(kind: &ObjectKind) -> u8 {
    match kind {
        ObjectKind::Fixture { .. } | ObjectKind::Hoist { .. } | ObjectKind::Note { .. } => 0,
        ObjectKind::Truss { .. }
        | ObjectKind::TrussNode { .. }
        | ObjectKind::Batten { .. }
        | ObjectKind::Beam { .. }
        | ObjectKind::Support { .. } => 1,
        ObjectKind::Wall { .. }
        | ObjectKind::Railing { .. }
        | ObjectKind::Curtain { .. }
        | ObjectKind::Masking { .. }
        | ObjectKind::Proscenium { .. } => 2,
        ObjectKind::Platform { .. }
        | ObjectKind::Stair { .. }
        | ObjectKind::SeatRow { .. }
        | ObjectKind::Model { .. } => 3,
        ObjectKind::Floor { .. } => 4,
        ObjectKind::Ceiling { .. } => 5,
        ObjectKind::WingSet { .. } | ObjectKind::TrussRun { .. } | ObjectKind::Group { .. } => 6,
        // Underlays lie below everything and are picked last.
        ObjectKind::Underlay { .. } => 7,
    }
}

/// Locked underlays cannot be picked or box-selected.
pub fn pickable(o: &Object) -> bool {
    !matches!(o.kind, ObjectKind::Underlay { locked: true, .. })
}

/// Distance from `p` to the object's plan in mm; 0 inside filled areas.
pub fn distance(prims: &[PlanPrim], p: P2) -> f64 {
    prims.iter().map(|q| q.distance(p)).fold(f64::INFINITY, f64::min)
}

/// The object under `p` among `ids`, within `tolerance` mm. Rank first (fixtures over
/// truss over walls over floors), then distance.
pub fn pick(doc: &Document, ids: impl IntoIterator<Item = Id>, p: P2, tolerance: f64, style: &PlanStyle) -> Option<Id> {
    pick_by(doc, ids, p, tolerance, |o| std::borrow::Cow::Owned(plan(doc, o, style)))
}

/// [`pick`] with the objects' primitives from `prims_of` (a view's cache).
pub fn pick_by<'a>(
    doc: &Document,
    ids: impl IntoIterator<Item = Id>,
    p: P2,
    tolerance: f64,
    mut prims_of: impl FnMut(&Object) -> std::borrow::Cow<'a, [PlanPrim]>,
) -> Option<Id> {
    let mut best: Option<(u8, f64, Id)> = None;
    for id in ids {
        let Some(o) = doc.objects.get(&id).filter(|o| pickable(o)) else { continue };
        let prims = prims_of(o);
        if bounds(&prims).distance(p) > tolerance {
            continue;
        }
        let d = distance(&prims, p);
        if d > tolerance {
            continue;
        }
        let key = (rank(&o.kind), d, id);
        if best.is_none_or(|b| (key.0, key.1) < (b.0, b.1)) {
            best = Some(key);
        }
    }
    best.map(|b| b.2)
}

/// How a selection box decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxMode {
    /// Only objects entirely inside (dragged left to right).
    Window,
    /// Everything the box touches (dragged right to left).
    Crossing,
}

pub fn in_box(
    doc: &Document,
    ids: impl IntoIterator<Item = Id>,
    rect: Bounds,
    mode: BoxMode,
    style: &PlanStyle,
) -> Vec<Id> {
    ids.into_iter()
        .filter(|id| {
            let Some(o) = doc.objects.get(id).filter(|o| pickable(o)) else { return false };
            let prims = plan(doc, o, style);
            let b = bounds(&prims);
            match mode {
                BoxMode::Window => rect.contains_bounds(&b),
                BoxMode::Crossing => rect.intersects(&b) && touches(&prims, &rect),
            }
        })
        .collect()
}

/// Whether any primitive comes inside the rectangle (by its points, or the rectangle's
/// corners being inside a filled area, or an edge crossing it).
fn touches(prims: &[PlanPrim], rect: &Bounds) -> bool {
    let corners = [rect.min, [rect.max[0], rect.min[1]], rect.max, [rect.min[0], rect.max[1]]];
    let edges_hit = |points: &[P2], closed: bool| {
        let n = points.len();
        let segs = if closed { n } else { n.saturating_sub(1) };
        (0..segs).any(|i| segment_hits_rect(points[i], points[(i + 1) % n], rect))
    };
    prims.iter().any(|q| {
        if corners.iter().any(|c| q.distance(*c) <= 0.0) {
            return true;
        }
        match q {
            PlanPrim::Polyline { points, closed, .. } => edges_hit(points, *closed),
            PlanPrim::Polygon { points, .. } => edges_hit(points, true),
            _ => rect.intersects(&q.extent()),
        }
    })
}

fn segment_hits_rect(a: P2, b: P2, r: &Bounds) -> bool {
    // Sample-free test: clip with Liang–Barsky.
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    let d = math::sub(b, a);
    for (p, q) in [(-d[0], a[0] - r.min[0]), (d[0], r.max[0] - a[0]), (-d[1], a[1] - r.min[1]), (d[1], r.max[1] - a[1])]
    {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// Something with a hanging rail (truss, fly bar, beam) under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RailHit {
    pub id: Id,
    /// mm along the host's local x, kept on the rail.
    pub along: f64,
    /// The point on the host's axis in world plan mm.
    pub point: P2,
    /// The host's rail: [`Rail::at`] gives the hanging point.
    pub rail: Rail,
}

/// The nearest host whose band (its width plus `tolerance`) contains `p`.
pub fn rail_at(doc: &Document, ids: impl IntoIterator<Item = Id>, p: P2, tolerance: f64) -> Option<RailHit> {
    let mut best: Option<(f64, RailHit)> = None;
    for id in ids {
        let Some(rail) = doc.objects.get(&id).and_then(|o| mounts::rail(&o.kind)) else { continue };
        let Some(w) = stagecraft_core::geom::world(doc, id) else { continue };
        let a = crate::kinds::to_plan(&w, [rail.min, 0.0, 0.0]);
        let b = crate::kinds::to_plan(&w, [rail.max, 0.0, 0.0]);
        let t = math::project_t(a, b, p);
        let on = math::lerp(a, b, t);
        let d = math::dist(on, p);
        if d <= rail.width / 2.0 + tolerance && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, RailHit { id, along: rail.min + t * (rail.max - rail.min), point: on, rail }));
        }
    }
    best.map(|b| b.1)
}

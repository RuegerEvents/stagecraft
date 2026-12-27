//! Walls: the centre line thickened to a filled band, cut-wall style.

use glam::{DAffine3, DVec3};
use stagecraft_core::model::P2;
use stagecraft_core::{Object, ObjectKind};

use stagecraft_core::model::{DoorHinge, DoorSwing, Opening};
use stagecraft_core::wall::{self, Placed, Stretch, Top};

use super::to_plan_2d;
use crate::math::{add, dist, normalize, offset_polyline, perp, scale, sub};
use crate::{FillClass, LineClass, Lod, MaterialClass, Mesh, PlanPrim, PlanStyle};

pub fn plan(w: &DAffine3, obj: &Object, style: &PlanStyle) -> Vec<PlanPrim> {
    let ObjectKind::Wall { path, thickness, height, openings, top } = &obj.kind else { return Vec::new() };
    let placed: Vec<Placed> =
        wall::place(path, Top::new(*height, top), *thickness, openings).into_iter().flatten().collect();
    if placed.is_empty() {
        return plain_plan(w, path, *thickness, style);
    }
    let (pts, closed) = wall::centre_line(path);
    let st = wall::stretches(&pts, closed, *thickness);
    let total: f64 = st.iter().map(|s| s.length).sum();
    // Solid pieces between the openings, by distance along the path.
    let mut cuts: Vec<(f64, f64)> =
        placed.iter().map(|p| (st[p.stretch].start + p.a, st[p.stretch].start + p.b)).collect();
    cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut pieces: Vec<(f64, f64)> = Vec::new();
    if closed {
        for k in 0..cuts.len() {
            let from = cuts[k].1;
            let to = if k + 1 < cuts.len() { cuts[k + 1].0 } else { cuts[0].0 + total };
            pieces.push((from, to));
        }
    } else {
        let mut from = 0.0;
        for c in &cuts {
            pieces.push((from, c.0));
            from = c.1;
        }
        pieces.push((from, total));
    }
    let mut out = Vec::new();
    for (from, to) in pieces {
        let local = slice(&st, total, closed, from, to);
        if local.len() < 2 {
            continue;
        }
        let centre: Vec<P2> = local.iter().map(|p| to_plan_2d(w, *p)).collect();
        let mut band = offset_polyline(&centre, thickness / 2.0);
        band.extend(offset_polyline(&centre, -thickness / 2.0).into_iter().rev());
        out.push(PlanPrim::Polygon { points: band, fill: FillClass::Wall, line: Some(LineClass::Thick) });
        if style.centre_lines {
            out.push(PlanPrim::line(centre, LineClass::Centre));
        }
    }
    for p in &placed {
        out.extend(opening_plan(w, &st[p.stretch], p, &openings[p.index], *thickness, *height));
    }
    out
}

/// The centre line between two distances along it (wall-local), corners included.
/// On a ring, `to` may run past the end and on from the start.
fn slice(st: &[Stretch], total: f64, closed: bool, from: f64, to: f64) -> Vec<P2> {
    let at = |s: &Stretch, d: f64| {
        let t = ((d - s.start) / s.length.max(1e-12)).clamp(0.0, 1.0);
        [s.from[0] + (s.to[0] - s.from[0]) * t, s.from[1] + (s.to[1] - s.from[1]) * t]
    };
    let laps = if closed { 2 } else { 1 };
    let mut pts: Vec<P2> = Vec::new();
    for lap in 0..laps {
        let off = lap as f64 * total;
        for s in st {
            let (s0, s1) = (s.start + off, s.start + s.length + off);
            if s1 < from - 1e-9 || s0 > to + 1e-9 {
                continue;
            }
            let shifted = Stretch { start: s0, ..*s };
            let a = at(&shifted, from.max(s0));
            let b = at(&shifted, to.min(s1));
            if pts.last().is_none_or(|q| dist(*q, a) > 1e-6) {
                pts.push(a);
            }
            if dist(a, b) > 1e-6 {
                pts.push(b);
            }
        }
    }
    pts
}

/// Door leaves and swing arcs, window lines, the dashed head of an opening below the
/// wall's top.
fn opening_plan(w: &DAffine3, s: &Stretch, p: &Placed, o: &Opening, thickness: f64, height: f64) -> Vec<PlanPrim> {
    let d = normalize(sub(s.to, s.from));
    let left = perp(d);
    let c = |x: f64| add(s.from, scale(d, x));
    let face = |x: f64, side: f64| to_plan_2d(w, add(c(x), scale(left, side * thickness / 2.0)));
    let mut out = Vec::new();
    if p.top < height - 1e-6 || p.sill > 1e-6 {
        let class = if p.sill > 1e-6 { LineClass::Thin } else { LineClass::Hidden };
        for side in [1.0, -1.0] {
            out.push(PlanPrim::line(vec![face(p.a, side), face(p.b, side)], class));
        }
    }
    let Some(door) = o.door else { return out };
    let side = match door.swing {
        DoorSwing::Left => 1.0,
        DoorSwing::Right => -1.0,
    };
    let out_dir = scale(left, side);
    let jamb = |x: f64| add(c(x), scale(left, side * thickness / 2.0));
    // (hinge, the jamb the leaf closes against, leaf length)
    let width = p.b - p.a;
    let leaves: Vec<(P2, P2, f64)> = if door.leaves >= 2 {
        let mid = jamb((p.a + p.b) / 2.0);
        vec![(jamb(p.a), mid, width / 2.0), (jamb(p.b), mid, width / 2.0)]
    } else {
        match door.hinge {
            DoorHinge::Start => vec![(jamb(p.a), jamb(p.b), width)],
            DoorHinge::End => vec![(jamb(p.b), jamb(p.a), width)],
        }
    };
    for (hinge, shut, len) in leaves {
        let open = add(hinge, scale(out_dir, len));
        out.push(PlanPrim::line(vec![to_plan_2d(w, hinge), to_plan_2d(w, open)], LineClass::Medium));
        let a0 = (open[1] - hinge[1]).atan2(open[0] - hinge[0]);
        let mut a1 = (shut[1] - hinge[1]).atan2(shut[0] - hinge[0]);
        while a1 - a0 > std::f64::consts::PI {
            a1 -= std::f64::consts::TAU;
        }
        while a0 - a1 > std::f64::consts::PI {
            a1 += std::f64::consts::TAU;
        }
        let arc: Vec<P2> = (0..=16)
            .map(|k| {
                let t = a0 + (a1 - a0) * k as f64 / 16.0;
                to_plan_2d(w, [hinge[0] + len * t.cos(), hinge[1] + len * t.sin()])
            })
            .collect();
        out.push(PlanPrim::line(arc, LineClass::Thin));
    }
    out
}

fn plain_plan(w: &DAffine3, path: &[P2], thickness: f64, style: &PlanStyle) -> Vec<PlanPrim> {
    let centre: Vec<_> = path.iter().map(|p| to_plan_2d(w, *p)).collect();
    if centre.len() < 2 {
        return Vec::new();
    }
    let mut ring = centre.clone();
    ring.dedup_by(|a, b| dist(*a, *b) < 1e-6);
    if ring.len() > 3 && dist(ring[0], ring[ring.len() - 1]) < 1e-6 {
        // A closed ring: mitred all round. Filled as two halves split along the mitres
        // of the first corner and the one halfway round, outlined as two rings so the
        // splits do not show.
        ring.pop();
        let outer = offset_ring(&ring, thickness / 2.0);
        let inner = offset_ring(&ring, -thickness / 2.0);
        let n = ring.len();
        let half = |from: usize, to: usize| {
            let idx: Vec<usize> = (0..=((to + n - from) % n)).map(|i| (from + i) % n).collect();
            let mut pts: Vec<P2> = idx.iter().map(|&i| outer[i]).collect();
            pts.extend(idx.iter().rev().map(|&i| inner[i]));
            PlanPrim::Polygon { points: pts, fill: FillClass::Wall, line: None }
        };
        let k = n / 2;
        let mut out = vec![
            half(0, k),
            half(k, 0),
            PlanPrim::Polyline { points: outer, closed: true, line: LineClass::Thick },
            PlanPrim::Polyline { points: inner, closed: true, line: LineClass::Thick },
        ];
        if style.centre_lines {
            out.push(PlanPrim::Polyline { points: ring, closed: true, line: LineClass::Centre });
        }
        return out;
    }
    let mut band = offset_polyline(&centre, thickness / 2.0);
    band.extend(offset_polyline(&centre, -thickness / 2.0).into_iter().rev());
    let mut out = vec![PlanPrim::Polygon { points: band, fill: FillClass::Wall, line: Some(LineClass::Thick) }];
    if style.centre_lines {
        out.push(PlanPrim::line(centre, LineClass::Centre));
    }
    out
}

/// The band extruded from local z 0 up to the top edge, with mitred corners. A path
/// whose last point meets its first closes into a ring, mitred at the join too.
/// Openings are cut through it: each stretch is split at their jambs into strips,
/// and the faces share their corners exactly, so the mesh stays watertight.
pub fn mesh(obj: &Object, _lod: Lod) -> Mesh {
    let ObjectKind::Wall { path, height, thickness, openings, top } = &obj.kind else { return Mesh::empty() };
    let mut m = Mesh::empty();
    m.set_material(MaterialClass::Wall);
    let (pts, closed) = wall::centre_line(path);
    if pts.len() < 2 || *height <= 0.0 || *thickness <= 0.0 {
        return m;
    }
    let (left, right) = if closed {
        (offset_ring(&pts, thickness / 2.0), offset_ring(&pts, -thickness / 2.0))
    } else {
        (offset_polyline(&pts, thickness / 2.0), offset_polyline(&pts, -thickness / 2.0))
    };
    let st = wall::stretches(&pts, closed, *thickness);
    let placed: Vec<Placed> =
        wall::place(path, Top::new(*height, top), *thickness, openings).into_iter().flatten().collect();
    let n = pts.len();
    let at = |p: P2, z: f64| DVec3::new(p[0], p[1], z);
    let edge = Top::new(*height, top);
    let total: f64 = st.iter().map(|s| s.length).sum();
    // Heights of the top edge on both sides of a distance; a ring runs on past its start.
    let limits = |x: f64| -> (f64, f64) {
        let (first, last) = (x < 1e-6, x > total - 1e-6);
        match (closed, first, last) {
            (true, true, _) | (true, _, true) => (edge.before(total), edge.after(0.0)),
            (false, true, _) => (edge.after(0.0), edge.after(0.0)),
            (false, _, true) => (edge.before(total), edge.before(total)),
            _ => (edge.before(x), edge.after(x)),
        }
    };
    for (i, s) in st.iter().enumerate() {
        let j = (i + 1) % n;
        let d = normalize(sub(s.to, s.from));
        let nl = perp(d);
        let holes: Vec<&Placed> = placed.iter().filter(|p| p.stretch == i).collect();
        // Breakpoints along the stretch (jambs, bends and steps of the top edge) and the
        // hole each strip between them lies in.
        let mut xs = vec![0.0, s.length];
        xs.extend(holes.iter().flat_map(|p| [p.a, p.b]));
        xs.extend(edge.breaks().map(|b| b - s.start).filter(|x| *x > 1e-6 && *x < s.length - 1e-6));
        xs.sort_by(f64::total_cmp);
        xs.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        let strips: Vec<Option<&Placed>> = xs
            .windows(2)
            .map(|w| {
                let mid = (w[0] + w[1]) / 2.0;
                holes.iter().find(|p| mid > p.a && mid < p.b).copied()
            })
            .collect();
        let side = |k: usize, sign: f64| -> P2 {
            if k == 0 {
                if sign > 0.0 { left[i] } else { right[i] }
            } else if k == xs.len() - 1 {
                if sign > 0.0 { left[j] } else { right[j] }
            } else {
                add(add(s.from, scale(d, xs[k])), scale(nl, sign * thickness / 2.0))
            }
        };
        let tops: Vec<(f64, f64)> = xs.iter().map(|x| limits(s.start + x)).collect();
        // Heights where faces meet at breakpoint k: the base, the top edge and the edges
        // of the holes on either side.
        let levels = |k: usize, lo: f64, hi: f64| -> Vec<f64> {
            let mut v = vec![0.0, tops[k].0, tops[k].1];
            for p in [k.checked_sub(1).and_then(|q| strips.get(q)), strips.get(k)].into_iter().flatten().flatten() {
                v.extend([p.sill, p.top]);
            }
            v.retain(|z| *z >= lo - 1e-9 && *z <= hi + 1e-9);
            v.sort_by(f64::total_cmp);
            v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            v
        };
        let left_n = DVec3::new(nl[0], nl[1], 0.0);
        let along = DVec3::new(d[0], d[1], 0.0);
        let across = |m: &mut Mesh, k: usize, lo: f64, hi: f64, facing: DVec3| {
            let (l, r) = (side(k, 1.0), side(k, -1.0));
            oriented_quad(m, [at(l, lo), at(r, lo), at(r, hi), at(l, hi)], facing);
        };
        for (k, strip) in strips.iter().enumerate() {
            let (k0, k1) = (k, k + 1);
            // The top edge over this strip, and the bands of wall from a level to it or to
            // the sill: (bottom, top at the start, top at the end).
            let (h0, h1) = (tops[k0].1, tops[k1].0);
            let bands: Vec<(f64, f64, f64)> = match strip {
                None => vec![(0.0, h0, h1)],
                Some(p) => {
                    let mut b = Vec::new();
                    if p.sill > 1e-6 {
                        b.push((0.0, p.sill, p.sill));
                    }
                    if p.top < h0.max(h1) - 1e-6 {
                        b.push((p.top, h0, h1));
                    }
                    b
                }
            };
            let (l0, l1, r0, r1) = (side(k0, 1.0), side(k1, 1.0), side(k0, -1.0), side(k1, -1.0));
            for (lo, hi0, hi1) in bands {
                for sign in [1.0, -1.0] {
                    let c0: Vec<DVec3> = levels(k0, lo, hi0).into_iter().map(|z| at(side(k0, sign), z)).collect();
                    let c1: Vec<DVec3> = levels(k1, lo, hi1).into_iter().map(|z| at(side(k1, sign), z)).collect();
                    zip(&mut m, &c0, &c1, left_n * sign);
                }
                oriented_quad(&mut m, [at(r0, hi0), at(r1, hi1), at(l1, hi1), at(l0, hi0)], DVec3::Z);
                oriented_quad(&mut m, [at(r0, lo), at(l0, lo), at(l1, lo), at(r1, lo)], -DVec3::Z);
            }
            // Jambs: the faces across the wall at the sides of a hole.
            if let Some(p) = strip {
                let same = |o: Option<&Option<&Placed>>| o.copied().flatten().is_some_and(|q| q.index == p.index);
                if !same(k.checked_sub(1).and_then(|q| strips.get(q))) {
                    across(&mut m, k0, p.sill, p.top, along);
                }
                if !same(strips.get(k + 1)) {
                    across(&mut m, k1, p.sill, p.top, -along);
                }
            }
            // A step in the top edge where this strip starts.
            let (before, after) = tops[k0];
            if (before - after).abs() > 1e-6 {
                let facing = if before > after { along } else { -along };
                across(&mut m, k0, before.min(after), before.max(after), facing);
            }
        }
    }
    if !closed {
        let (h0, h1) = (edge.after(0.0), edge.before(total));
        let (l, r) = (left[0], right[0]);
        m.quad(at(l, 0.0), at(r, 0.0), at(r, h0), at(l, h0));
        let (l, r) = (left[n - 1], right[n - 1]);
        m.quad(at(r, 0.0), at(l, 0.0), at(l, h1), at(r, h1));
    }
    // Doors: closed leaves in the middle of the wall (the plan draws them open), each
    // its own closed box with a small gap to the jambs and to the other leaf; grey, so a
    // closed door reads apart from the wall and from a hole.
    m.set_material(MaterialClass::Generic);
    for p in &placed {
        let Some(door) = openings.get(p.index).and_then(|o| o.door.as_ref()) else { continue };
        let s = &st[p.stretch];
        let (d, nl) = (normalize(sub(s.to, s.from)), perp(normalize(sub(s.to, s.from))));
        let half = (thickness / 2.0).min(DOOR_LEAF / 2.0);
        let leaves = door.leaves.clamp(1, 2) as usize;
        let w = (p.b - p.a) / leaves as f64;
        let q = |x: f64, y: f64| add(add(s.from, scale(d, x)), scale(nl, y));
        for k in 0..leaves {
            let (x0, x1) = (p.a + w * k as f64 + DOOR_GAP, p.a + w * (k + 1) as f64 - DOOR_GAP);
            if x1 > x0 && p.top - DOOR_GAP > p.sill {
                m.extrude(&[q(x0, -half), q(x1, -half), q(x1, half), q(x0, half)], p.sill, p.top - DOOR_GAP);
            }
        }
    }
    m
}

/// Thickness of a door leaf in 3D, mm.
const DOOR_LEAF: f64 = 50.0;
/// Gap around a door leaf in 3D, mm.
const DOOR_GAP: f64 = 4.0;

/// A quad whose winding is turned to face `normal`.
fn oriented_quad(m: &mut Mesh, q: [DVec3; 4], normal: DVec3) {
    let n = (q[1] - q[0]).cross(q[3] - q[0]) + (q[3] - q[2]).cross(q[1] - q[2]);
    if n.dot(normal) < 0.0 {
        m.quad(q[0], q[3], q[2], q[1]);
    } else {
        m.quad(q[0], q[1], q[2], q[3]);
    }
}

/// A flat face between two vertical chains of points (bottom to top), triangulated
/// so every point is a corner of its triangles (no T-junctions), facing `normal`.
fn zip(m: &mut Mesh, c0: &[DVec3], c1: &[DVec3], normal: DVec3) {
    if c0.len() < 2 && c1.len() < 2 {
        return;
    }
    let mut pts: Vec<DVec3> = c0.to_vec();
    pts.extend_from_slice(c1);
    let o = c0.len();
    let (mut i, mut j) = (0, 0);
    let mut tris: Vec<[usize; 3]> = Vec::new();
    while i + 1 < c0.len() || j + 1 < c1.len() {
        let up0 = i + 1 < c0.len();
        let up1 = j + 1 < c1.len();
        let take0 = up0 && (!up1 || c0[i + 1].z <= c1[j + 1].z);
        if take0 {
            tris.push([i, i + 1, o + j]);
            i += 1;
        } else {
            tris.push([i, o + j + 1, o + j]);
            j += 1;
        }
    }
    for t in &mut tris {
        let (a, b, c) = (pts[t[0]], pts[t[1]], pts[t[2]]);
        if (b - a).cross(c - a).dot(normal) < 0.0 {
            t.swap(1, 2);
        }
    }
    m.flat(&pts, &tris, normal);
}

/// [`offset_polyline`] for a closed ring: every corner is mitred.
fn offset_ring(pts: &[P2], d: f64) -> Vec<P2> {
    let n = pts.len();
    // Wrap one point on each side, offset, and keep the middle.
    let mut wrapped = Vec::with_capacity(n + 2);
    wrapped.push(pts[n - 1]);
    wrapped.extend_from_slice(pts);
    wrapped.push(pts[0]);
    let off = offset_polyline(&wrapped, d);
    off[1..=n].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::triangulate;

    #[test]
    fn a_closed_wall_ring_fills_its_band_exactly() {
        let ring = vec![[0.0, 0.0], [4000.0, 0.0], [4000.0, 3000.0], [0.0, 3000.0], [0.0, 0.0]];
        let obj = Object {
            id: stagecraft_core::Id::nil(),
            name: String::new(),
            layer: stagecraft_core::Id::nil(),
            tags: Vec::new(),
            parent: None,
            placement: Default::default(),
            kind: ObjectKind::Wall { path: ring, height: 3000.0, thickness: 200.0, openings: vec![], top: vec![] },
            style: Default::default(),
            attrs: Default::default(),
            sketch: None,
        };
        let prims = plan(&DAffine3::IDENTITY, &obj, &PlanStyle::default());
        let area: f64 = prims[..2]
            .iter()
            .flat_map(|p| {
                let PlanPrim::Polygon { points, .. } = p else { panic!() };
                triangulate(points).into_iter().map(|t| [points[t[0]], points[t[1]], points[t[2]]])
            })
            .map(|[a, b, c]| ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.0)
            .sum();
        let band = 4200.0 * 3200.0 - 3800.0 * 2800.0;
        assert!((area - band).abs() < 1.0, "{area} vs {band}");
        assert_eq!(prims.len(), 4);
    }

    fn wall(path: Vec<P2>, openings: Vec<Opening>) -> Object {
        Object {
            id: stagecraft_core::Id::nil(),
            name: String::new(),
            layer: stagecraft_core::Id::nil(),
            tags: Vec::new(),
            parent: None,
            placement: Default::default(),
            kind: ObjectKind::Wall { path, height: 3000.0, thickness: 200.0, openings, top: vec![] },
            style: Default::default(),
            attrs: Default::default(),
            sketch: None,
        }
    }

    fn hole(at: f64, width: f64, height: f64, sill: f64, door: bool) -> Opening {
        let door = door.then_some(stagecraft_core::model::Door {
            leaves: 2,
            hinge: DoorHinge::Start,
            swing: DoorSwing::Right,
        });
        Opening { at, width, height, sill, door }
    }

    #[test]
    fn openings_cut_through_and_the_wall_stays_watertight() {
        let open = vec![[0.0, 0.0], [5000.0, 0.0], [5000.0, 4000.0]];
        let cuts = vec![
            hole(1000.0, 900.0, 2100.0, 0.0, true),      // door with a lintel
            hole(3000.0, 1200.0, 1000.0, 1000.0, false), // window
            hole(7000.0, 1000.0, 3000.0, 0.0, false),    // passage, full height
        ];
        let full = wall(open.clone(), vec![]);
        let cut = wall(open, cuts);
        let (m0, m1) = (mesh(&full, Lod::Full), mesh(&cut, Lod::Full));
        assert!(m1.is_watertight());
        // The door's two closed leaves (50 mm thick) stand in its hole.
        let leaves = 50.0 * 2.0 * (900.0 / 2.0 - 8.0) * (2100.0 - 4.0);
        let removed = 200.0 * (900.0 * 2100.0 + 1200.0 * 1000.0 + 1000.0 * 3000.0) - leaves;
        assert!((m0.volume() - m1.volume() - removed).abs() < 1e3, "{} vs {}", m0.volume() - m1.volume(), removed);
        // In plan: three pieces of wall, a double door's two leaves and arcs, dashed heads.
        let prims = plan(&DAffine3::IDENTITY, &cut, &PlanStyle::default());
        let bands = prims.iter().filter(|p| matches!(p, PlanPrim::Polygon { fill: FillClass::Wall, .. })).count();
        assert_eq!(bands, 4, "solid pieces between three openings");
        let leaves = prims.iter().filter(|p| matches!(p, PlanPrim::Polyline { line: LineClass::Medium, .. })).count();
        assert_eq!(leaves, 2);
        // A door in a closed ring.
        let ring = vec![[0.0, 0.0], [4000.0, 0.0], [4000.0, 3000.0], [0.0, 3000.0], [0.0, 0.0]];
        let r = wall(ring, vec![hole(2000.0, 1000.0, 2000.0, 0.0, true), hole(9000.0, 800.0, 2000.0, 0.0, false)]);
        assert!(mesh(&r, Lod::Full).is_watertight());
        let bands = plan(&DAffine3::IDENTITY, &r, &PlanStyle::default())
            .iter()
            .filter(|p| matches!(p, PlanPrim::Polygon { fill: FillClass::Wall, .. }))
            .count();
        assert_eq!(bands, 2);
    }

    #[test]
    fn a_gable_a_step_and_a_ring_with_a_sloped_top_stay_watertight() {
        let with_top = |mut o: Object, points: &[P2]| {
            let ObjectKind::Wall { top, height, .. } = &mut o.kind else { unreachable!() };
            *top = points.to_vec();
            *height = points.iter().map(|p| p[1]).fold(0.0, f64::max);
            o
        };
        let line = vec![[0.0, 0.0], [8000.0, 0.0]];
        let gable = [[0.0, 3000.0], [4000.0, 6000.0], [8000.0, 3000.0]];
        let m = mesh(&with_top(wall(line.clone(), vec![]), &gable), Lod::Full);
        assert!(m.is_watertight());
        assert!((m.volume() - 200.0 * 8000.0 * 4500.0).abs() < 1e4, "{}", m.volume());
        // A window across the ridge line, a door under the slope and a step.
        let cuts = vec![hole(4000.0, 1000.0, 1000.0, 1500.0, false), hole(1500.0, 900.0, 2100.0, 0.0, true)];
        let step = [[0.0, 3000.0], [4000.0, 6000.0], [6000.0, 4500.0], [6000.0, 5500.0], [8000.0, 5000.0]];
        assert!(mesh(&with_top(wall(line, cuts), &step), Lod::Full).is_watertight());
        // Around corners, with a step on a corner and one where the ring closes.
        let ring = vec![[0.0, 0.0], [4000.0, 0.0], [4000.0, 3000.0], [0.0, 3000.0], [0.0, 0.0]];
        let top = [[0.0, 3000.0], [4000.0, 5000.0], [4000.0, 4000.0], [14000.0, 3500.0]];
        let m = mesh(&with_top(wall(ring, vec![]), &top), Lod::Full);
        assert!(m.is_watertight());
        assert!(m.volume() > 0.0);
    }
}

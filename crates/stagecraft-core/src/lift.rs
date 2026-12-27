//! How a truss, run or fly bar shares its load between the hoists that hold it.
//!
//! A hoist holds a body when the body is attached to it, or when its hook sits on the
//! body: no link has to be drawn or kept up to date. Straight bodies are beams on their
//! hoists: two follow the lever rule, three or more a continuous beam with hooks at the
//! same height and one stiffness throughout. Bent runs are rigid plates on equally stiff
//! hoists. A chain cannot push, so a hoist that would have to goes slack and the others
//! carry. All of it is static: no dynamic factor, no bending of the truss itself.

use std::collections::BTreeMap;

use glam::{DAffine3, DVec2, DVec3};
use serde::Serialize;

use crate::load::Index;
use crate::model::{Document, Id, Object, ObjectKind};
use crate::{catalog, geom};

/// A hook this far beside, or beyond the end of, a body still holds it, mm.
const BESIDE: f64 = 150.0;
/// A hook this far above a body still holds it (a sling), mm.
const ABOVE: f64 = 350.0;
/// Hooks closer than this share one point of the beam, m.
const SAME: f64 = 0.05;
/// A bent run or a single hoist balances when its load is this close below, m.
const BALANCED: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// One hoist carries everything.
    Single,
    /// Two hoists: exact from equilibrium.
    Lever,
    /// Three or more in line: depends on hooks at the same height.
    Continuous,
    /// A bent run, rigid on equally stiff hoists.
    Rigid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    /// It would tilt: the load is not between the hoists that carry.
    Tips,
    /// The hoists cannot hold a bent run level, so no shares are given.
    Unsolved,
}

#[derive(Clone, Debug, Serialize)]
pub struct Share {
    pub hoist: Id,
    pub name: String,
    /// Along the body from its start; none for bent runs.
    pub along_mm: Option<f64>,
    pub kg: f64,
    /// The chain hangs loose.
    pub slack: bool,
}

/// One body and the hoists that hold it.
#[derive(Clone, Debug, Serialize)]
pub struct Lift {
    pub body: Id,
    pub name: String,
    pub total_kg: f64,
    /// Parts without a weight; the shares leave them out.
    pub unknown: usize,
    pub method: Method,
    pub status: Status,
    pub shares: Vec<Share>,
}

impl Lift {
    /// For reports: kg and mm to one decimal.
    pub(crate) fn rounded(mut self) -> Self {
        let r = |x: f64| (x * 10.0).round() / 10.0;
        self.total_kg = r(self.total_kg);
        for s in &mut self.shares {
            s.kg = r(s.kg);
            s.along_mm = s.along_mm.map(r);
        }
        self
    }
}

/// A straight piece of a body in world mm.
struct Piece {
    world: DAffine3,
    min: f64,
    max: f64,
    width: f64,
    height: f64,
}

fn piece(doc: &Document, o: &Object) -> Option<Piece> {
    let (min, max, width, height) = match &o.kind {
        ObjectKind::TrussNode { profile, .. } => {
            let p = catalog::truss_profile_or_fallback(profile);
            (0.0, 0.0, p.width, p.height)
        }
        ObjectKind::Truss { profile, length } => {
            let p = catalog::truss_profile_or_fallback(profile);
            (0.0, *length, p.width, p.height)
        }
        ObjectKind::Batten { length, .. } => (-length / 2.0, length / 2.0, 48.0, 48.0),
        _ => return None,
    };
    Some(Piece { world: geom::world(doc, o.id)?, min, max, width, height })
}

impl Piece {
    fn at(&self, x: f64) -> DVec3 {
        self.world.transform_point3(DVec3::X * x)
    }
    /// Distance of a hook from the axis if it is close enough to hold the piece.
    fn holds(&self, hook: DVec3) -> Option<f64> {
        let p = self.world.inverse().transform_point3(hook);
        let on = (self.min - BESIDE..=self.max + BESIDE).contains(&p.x)
            && p.y.abs() <= self.width / 2.0 + BESIDE
            && (-self.height / 2.0 - BESIDE..=self.height / 2.0 + ABOVE).contains(&p.z);
        on.then(|| DVec3::new(p.x - p.x.clamp(self.min, self.max), p.y, p.z).length())
    }
}

fn is_body(o: &Object) -> bool {
    matches!(o.kind, ObjectKind::Truss { .. } | ObjectKind::TrussRun { .. } | ObjectKind::Batten { .. })
}

/// What an object rests on: its nearest parent that is more than a folder.
fn rests_on(doc: &Document, o: &Object) -> Option<Id> {
    let mut cur = o.parent;
    for _ in 0..=doc.objects.len() {
        let p = doc.objects.get(&cur?)?;
        if !matches!(p.kind, ObjectKind::Group { .. }) {
            return Some(p.id);
        }
        cur = p.parent;
    }
    None
}

/// All bodies held by hoists, with each hoist's share.
pub fn lifts(index: &Index) -> Vec<Lift> {
    let doc = index.doc;
    let hoists: Vec<(&Object, DVec3)> = doc
        .objects
        .values()
        .filter(|o| matches!(o.kind, ObjectKind::Hoist { .. }))
        .filter_map(|o| Some((o, geom::world(doc, o.id)?.translation)))
        .collect();
    if hoists.is_empty() {
        return Vec::new();
    }
    let is_hoist = |id: Id| matches!(doc.objects[&id].kind, ObjectKind::Hoist { .. });
    // Bodies that hang free or on a hoist; others rest on what they are attached to.
    let mut bodies: Vec<(&Object, Option<Id>, Vec<Piece>)> = Vec::new();
    for o in doc.objects.values().filter(|o| is_body(o)) {
        let parent = rests_on(doc, o);
        if parent.is_some_and(|p| !is_hoist(p)) {
            continue;
        }
        let pieces: Vec<Piece> = match o.kind {
            ObjectKind::TrussRun { .. } => {
                index.children(o.id).iter().filter_map(|c| piece(doc, &doc.objects[c])).collect()
            }
            _ => piece(doc, o).into_iter().collect(),
        };
        if !pieces.is_empty() {
            bodies.push((o, parent, pieces));
        }
    }
    let mut held: BTreeMap<usize, Vec<(&Object, DVec3)>> = BTreeMap::new();
    for (h, hook) in &hoists {
        let attached: Vec<usize> = (0..bodies.len()).filter(|i| bodies[*i].1 == Some(h.id)).collect();
        if attached.is_empty() {
            let near = |b: &(&Object, Option<Id>, Vec<Piece>)| {
                b.2.iter().filter_map(|p| p.holds(*hook)).min_by(f64::total_cmp)
            };
            let best = bodies.iter().enumerate().filter_map(|(i, b)| Some((i, near(b)?)));
            if let Some((i, _)) = best.min_by(|a, b| a.1.total_cmp(&b.1)) {
                held.entry(i).or_default().push((h, *hook));
            }
        }
        for i in attached {
            held.entry(i).or_default().push((h, *hook));
        }
    }
    held.into_iter().map(|(i, by)| solve(index, bodies[i].0, &bodies[i].2, &by)).collect()
}

/// kg spread evenly from `a` to `b` (world mm); a point load when they coincide.
struct Weight {
    a: DVec3,
    b: DVec3,
    kg: f64,
}

/// Every weight in the body's tree where it sits. The hoists themselves hang on their
/// own chains, also when they are attached to the truss to move with it.
fn weights(index: &Index, body: Id) -> (Vec<Weight>, usize) {
    let doc = index.doc;
    let (mut out, mut unknown) = (Vec::new(), 0);
    let mut stack = vec![body];
    while let Some(id) = stack.pop() {
        let o = &doc.objects[&id];
        if matches!(o.kind, ObjectKind::Hoist { .. }) {
            continue;
        }
        let (kg, missing) = index.own(id);
        unknown += missing;
        if kg > 0.0
            && let Some(w) = geom::world(doc, id)
        {
            let (a, b) = match piece(doc, o) {
                Some(p) => (p.at(p.min), p.at(p.max)),
                _ => (w.translation, w.translation),
            };
            out.push(Weight { a, b, kg });
        }
        stack.extend_from_slice(index.children(id));
    }
    (out, unknown)
}

fn solve(index: &Index, body: &Object, pieces: &[Piece], by: &[(&Object, DVec3)]) -> Lift {
    let (loads, unknown) = weights(index, body.id);
    let total: f64 = loads.iter().map(|w| w.kg).sum();
    let flat = |p: DVec3| p.truncate() / 1000.0;
    let ends: Vec<DVec2> = pieces.iter().flat_map(|p| [flat(p.at(p.min)), flat(p.at(p.max))]).collect();
    // The axis: from the first end to the one farthest from it, and back.
    let far = |from: DVec2| *ends.iter().max_by(|a, b| a.distance(from).total_cmp(&b.distance(from))).unwrap();
    let (mut start, mut end) = (ends[0], far(ends[0]));
    if pieces.len() > 1 {
        start = far(end);
        end = far(start);
    }
    let dir = (end - start).normalize_or_zero();
    let straight = ends.iter().all(|p| (*p - start).perp_dot(dir).abs() < SAME);
    let centre = if total > 0.0 {
        loads.iter().map(|w| flat((w.a + w.b) / 2.0) * w.kg).sum::<DVec2>() / total
    } else {
        (start + end) / 2.0
    };
    let hooks: Vec<DVec2> = by.iter().map(|(_, p)| flat(*p)).collect();
    let n = by.len();
    let (method, status, kg) = if n == 1 {
        let off = centre.distance(hooks[0]);
        (Method::Single, if off > BALANCED { Status::Tips } else { Status::Ok }, vec![total])
    } else if straight && dir != DVec2::ZERO {
        let along = |p: DVec2| (p - start).dot(dir);
        let spread: Vec<(f64, f64, f64)> = loads.iter().map(|w| (along(flat(w.a)), along(flat(w.b)), w.kg)).collect();
        let (kg, ok) = beam(&spread, &hooks.iter().map(|p| along(*p)).collect::<Vec<_>>());
        let method = if n == 2 { Method::Lever } else { Method::Continuous };
        (method, if ok { Status::Ok } else { Status::Tips }, kg)
    } else {
        match plate(total, centre, &hooks) {
            Some((kg, true)) => (Method::Rigid, Status::Ok, kg),
            Some((kg, false)) => (Method::Rigid, Status::Tips, kg),
            None => (Method::Rigid, Status::Unsolved, Vec::new()),
        }
    };
    let mut shares: Vec<Share> = by
        .iter()
        .enumerate()
        .filter(|_| status != Status::Unsolved)
        .map(|(i, (h, _))| Share {
            hoist: h.id,
            name: h.name.clone(),
            along_mm: straight.then(|| (hooks[i] - start).dot(dir) * 1000.0),
            kg: kg[i],
            slack: kg[i] <= 1e-6 && total > 0.0,
        })
        .collect();
    shares.sort_by(|a, b| a.along_mm.unwrap_or(0.0).total_cmp(&b.along_mm.unwrap_or(0.0)));
    Lift { body: body.id, name: body.name.clone(), total_kg: total, unknown, method, status, shares }
}

/// Reactions of a straight beam under `loads` (from, to in m, kg) on supports at `at`
/// that can only pull up. False: the load is outside what still carries.
fn beam(loads: &[(f64, f64, f64)], at: &[f64]) -> (Vec<f64>, bool) {
    let total: f64 = loads.iter().map(|l| l.2).sum();
    let mut order: Vec<usize> = (0..at.len()).collect();
    order.sort_by(|a, b| at[*a].total_cmp(&at[*b]));
    // Hooks at one point count as one support.
    let mut points: Vec<(f64, Vec<usize>)> = Vec::new();
    for i in order {
        match points.last_mut() {
            Some((x, members)) if at[i] - *x < SAME => members.push(i),
            _ => points.push((at[i], vec![i])),
        }
    }
    let mut out = vec![0.0; at.len()];
    loop {
        if points.len() == 1 {
            let (x, members) = &points[0];
            let centre = loads.iter().map(|(a, b, kg)| (a + b) / 2.0 * kg).sum::<f64>() / total.max(1e-9);
            for i in members {
                out[*i] = total / members.len() as f64;
            }
            return (out, total <= 0.0 || (centre - x).abs() <= BALANCED);
        }
        let s: Vec<f64> = points.iter().map(|p| p.0).collect();
        let Some(r) = continuous(loads, &s) else { return (out, false) };
        let least = (0..r.len()).min_by(|a, b| r[*a].total_cmp(&r[*b])).unwrap();
        if r[least] < -1e-6 {
            points.remove(least);
            continue;
        }
        for ((_, members), kg) in points.iter().zip(&r) {
            for i in members {
                out[*i] = kg / members.len() as f64;
            }
        }
        return (out, true);
    }
}

/// Support reactions of a beam with constant stiffness, all supports level: equilibrium
/// plus zero deflection at every support (Macaulay's method). With two supports the
/// deflection terms drop out and the lever rule is left.
fn continuous(loads: &[(f64, f64, f64)], s: &[f64]) -> Option<Vec<f64>> {
    let n = s.len();
    let step = |x: f64, power: i32| if x > 0.0 { x.powi(power) } else { 0.0 };
    // Unknown: the n reactions, then slope and height of the free start.
    let mut m = vec![vec![0.0; n + 3]; n + 2];
    for (k, x) in s.iter().enumerate() {
        for (i, xi) in s.iter().enumerate() {
            m[k][i] = step(x - xi, 3) / 6.0;
        }
        m[k][n] = *x;
        m[k][n + 1] = 1.0;
        m[k][n + 2] = loads
            .iter()
            .map(|(a, b, kg)| {
                let (a, b) = (a.min(*b), a.max(*b));
                if b - a < 1e-6 {
                    kg * step(x - a, 3) / 6.0
                } else {
                    kg / (b - a) * (step(x - a, 4) - step(x - b, 4)) / 24.0
                }
            })
            .sum();
        m[n][k] = 1.0;
        m[n + 1][k] = *x;
    }
    m[n][n + 2] = loads.iter().map(|l| l.2).sum();
    m[n + 1][n + 2] = loads.iter().map(|(a, b, kg)| (a + b) / 2.0 * kg).sum();
    let mut r = gauss(m)?;
    r.truncate(n);
    Some(r)
}

/// Shares of a rigid level body on equally stiff hoists, dropping those that would push.
/// `None`: the hoists stand in one line and the load does not hang below it.
fn plate(total: f64, centre: DVec2, hooks: &[DVec2]) -> Option<(Vec<f64>, bool)> {
    let mut left: Vec<usize> = (0..hooks.len()).collect();
    let mut out = vec![0.0; hooks.len()];
    loop {
        // Coordinates from the first hook keep the equations well scaled.
        let o = hooks[left[0]];
        let far = left.iter().map(|i| hooks[*i] - o).max_by(|a, b| a.length().total_cmp(&b.length()))?;
        let dir = far.normalize_or_zero();
        let c = centre - o;
        let in_line = left.iter().all(|i| (hooks[*i] - o).perp_dot(dir).abs() < SAME);
        let whole = left.len() == hooks.len();
        let r: Vec<f64> = if in_line {
            if c.perp_dot(dir).abs() > BALANCED {
                // From the start: not solvable. After a chain went slack: it tips.
                return if whole { None } else { Some((vec![0.0; hooks.len()], false)) };
            }
            let at: Vec<f64> = left.iter().map(|i| (hooks[*i] - o).dot(dir)).collect();
            let (r, ok) = beam(&[(c.dot(dir), c.dot(dir), total)], &at);
            for (i, kg) in left.iter().zip(&r) {
                out[*i] = *kg;
            }
            return Some((out, ok));
        } else {
            let mut m = vec![vec![0.0; 4]; 3];
            for i in &left {
                let p = hooks[*i] - o;
                let v = [1.0, p.x, p.y];
                for (row, a) in m.iter_mut().zip(v) {
                    for (cell, b) in row.iter_mut().zip(v) {
                        *cell += a * b;
                    }
                }
            }
            for (row, v) in m.iter_mut().zip([total, total * c.x, total * c.y]) {
                row[3] = v;
            }
            let k = gauss(m)?;
            left.iter().map(|i| hooks[*i] - o).map(|p| k[0] + k[1] * p.x + k[2] * p.y).collect()
        };
        let least = (0..r.len()).min_by(|a, b| r[*a].total_cmp(&r[*b]))?;
        if r[least] < -1e-6 {
            left.remove(least);
            continue;
        }
        for (i, kg) in left.iter().zip(&r) {
            out[*i] = *kg;
        }
        return Some((out, true));
    }
}

/// Solve a linear system given as rows with the right-hand side last.
fn gauss(mut m: Vec<Vec<f64>>) -> Option<Vec<f64>> {
    let n = m.len();
    for c in 0..n {
        let p = (c..n).max_by(|a, b| m[*a][c].abs().total_cmp(&m[*b][c].abs()))?;
        if m[p][c].abs() < 1e-9 {
            return None;
        }
        m.swap(c, p);
        let pivot = m[c].clone();
        for (r, row) in m.iter_mut().enumerate() {
            if r != c {
                let f = row[c] / pivot[c];
                for (v, p) in row.iter_mut().zip(&pivot) {
                    *v -= f * p;
                }
            }
        }
    }
    Some((0..n).map(|i| m[i][n] / m[i][i]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: &[f64], b: &[f64]) {
        assert!(a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6), "{a:?} {b:?}");
    }

    #[test]
    fn textbook_beams() {
        // Lever rule with an overhang.
        near(&beam(&[(3.0, 3.0, 100.0)], &[1.0, 5.0]).0, &[50.0, 50.0]);
        near(&beam(&[(2.0, 2.0, 100.0)], &[1.0, 5.0]).0, &[75.0, 25.0]);
        // Even load on two and three equal spans: 3/8, 10/8, 3/8 and 0.4, 1.1, 1.1, 0.4 of w·l.
        near(&beam(&[(0.0, 2.0, 200.0)], &[0.0, 1.0, 2.0]).0, &[37.5, 125.0, 37.5]);
        near(&beam(&[(0.0, 3.0, 300.0)], &[0.0, 1.0, 2.0, 3.0]).0, &[40.0, 110.0, 110.0, 40.0]);
        // Two hooks at one point halve its share, in the order given.
        near(&beam(&[(0.0, 4.0, 100.0)], &[4.0, 0.0, 0.01]).0, &[50.0, 25.0, 25.0]);
    }

    #[test]
    fn a_chain_goes_slack_instead_of_pushing() {
        // One span loaded far out over the end: the first chain would have to push.
        let (r, ok) = beam(&[(6.0, 6.0, 100.0)], &[0.0, 1.0, 7.0]);
        assert!(ok && r[0] == 0.0, "{r:?}");
        near(&r, &[0.0, 100.0 / 6.0, 500.0 / 6.0]);
        let (r, ok) = beam(&[(6.0, 6.0, 100.0)], &[1.0, 5.0]);
        assert!(!ok);
        near(&r, &[0.0, 100.0]);
    }

    #[test]
    fn bent_runs() {
        let square = [DVec2::ZERO, DVec2::X * 4.0, DVec2::splat(4.0), DVec2::Y * 4.0];
        near(&plate(400.0, DVec2::splat(2.0), &square).unwrap().0, &[100.0; 4]);
        near(&plate(300.0, DVec2::new(1.0, 1.0), &square[..3]).unwrap().0, &[225.0, 0.0, 75.0]);
        // Two hoists hold a corner level only when the load hangs between them.
        assert!(plate(100.0, DVec2::new(3.0, 1.0), &[square[0], square[2]]).is_none());
        near(&plate(100.0, DVec2::splat(1.0), &[square[0], square[2]]).unwrap().0, &[75.0, 25.0]);
    }
}

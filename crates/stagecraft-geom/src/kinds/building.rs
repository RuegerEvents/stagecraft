//! Parts of the building: beams, stairs and railings.

use glam::{DAffine3, DVec3};
use stagecraft_core::model::{Infill, P2};
use stagecraft_core::{Object, ObjectKind, stair};

use super::{to_plan, to_plan_2d};
use crate::math::offset_polyline;
use crate::{FillClass, LineClass, Lod, MaterialClass, Mesh, PlanPrim, PlanStyle};

/// Square size of a handrail, mm.
const RAIL: f64 = 60.0;
/// Square size of a railing post, mm.
const POST: f64 = 50.0;
/// Largest distance between posts, mm.
const POST_SPACING: f64 = 1200.0;
/// Square size and largest spacing of balusters, mm.
const BALUSTER: (f64, f64) = (20.0, 120.0);
/// Height of a stair's handrail above the nosings, mm.
const STAIR_RAIL: f64 = 900.0;
/// Thickness of an open tread, mm.
const TREAD: f64 = 50.0;

// ---------------------------------------------------------------- beams

/// A beam from above: its outline dashed (it is overhead) around its axis.
pub fn beam_plan(w: &DAffine3, obj: &Object, _style: &PlanStyle) -> Vec<PlanPrim> {
    let ObjectKind::Beam { length, width, .. } = obj.kind else { return Vec::new() };
    let hw = width / 2.0;
    let p = |x: f64, y: f64| to_plan(w, [x, y, 0.0]);
    vec![
        PlanPrim::Polyline {
            points: vec![p(0.0, -hw), p(length, -hw), p(length, hw), p(0.0, hw)],
            closed: true,
            line: LineClass::Hidden,
        },
        PlanPrim::line(vec![p(0.0, 0.0), p(length, 0.0)], LineClass::Centre),
    ]
}

pub fn beam_mesh(obj: &Object) -> Mesh {
    let ObjectKind::Beam { length, width, height, .. } = obj.kind else { return Mesh::empty() };
    let mut m = Mesh::empty();
    m.set_material(MaterialClass::Timber);
    m.cuboid(DVec3::new(0.0, -width / 2.0, -height / 2.0), DVec3::new(length, width / 2.0, height / 2.0));
    m
}

// ---------------------------------------------------------------- stairs

/// A stair from above: treads, the walking line with an arrow up, and its handrails.
pub fn stair_plan(w: &DAffine3, obj: &Object, _style: &PlanStyle) -> Vec<PlanPrim> {
    let ObjectKind::Stair { width, rise, steps, going, landings, rail_left, rail_right, .. } = &obj.kind else {
        return Vec::new();
    };
    let hw = width / 2.0;
    let run = stair::run(*rise, *steps, *going, landings);
    let p = |x: f64, y: f64| to_plan_2d(w, [x, y]);
    let mut out = vec![PlanPrim::Polygon {
        points: vec![p(-hw, 0.0), p(hw, 0.0), p(hw, run), p(-hw, run)],
        fill: FillClass::Body,
        line: Some(LineClass::Medium),
    }];
    for t in stair::treads(*rise, *steps, *going, landings).iter().skip(1) {
        out.push(PlanPrim::line(vec![p(-hw, t.y0), p(hw, t.y0)], LineClass::Thin));
    }
    let head = (width * 0.12).min(*going);
    out.push(PlanPrim::line(vec![p(0.0, 0.0), p(0.0, run)], LineClass::Thin));
    out.push(PlanPrim::line(vec![p(-head, run - 1.5 * head), p(0.0, run), p(head, run - 1.5 * head)], LineClass::Thin));
    for (on, x) in [(*rail_left, RAIL - hw), (*rail_right, hw - RAIL)] {
        if on {
            out.push(PlanPrim::line(vec![p(x, 0.0), p(x, run)], LineClass::Thin));
        }
    }
    out
}

pub fn stair_mesh(obj: &Object, lod: Lod) -> Mesh {
    let ObjectKind::Stair { width, rise, steps, going, landings, rail_left, rail_right, solid } = &obj.kind else {
        return Mesh::empty();
    };
    let mut m = Mesh::empty();
    m.set_material(MaterialClass::Timber);
    let hw = width / 2.0;
    for t in stair::treads(*rise, *steps, *going, landings) {
        let below = if *solid { 0.0 } else { (t.z - TREAD).max(0.0) };
        m.cuboid(DVec3::new(-hw, t.y0, below), DVec3::new(hw, t.y1, t.z));
    }
    let line = stair::nosing_line(*rise, *steps, *going, landings);
    let at = |x: f64, dz: f64| -> Vec<DVec3> { line.iter().map(|[y, z]| DVec3::new(x, *y, z + dz)).collect() };
    if !solid {
        for x in [30.0 - hw, hw - 30.0] {
            for s in at(x, -110.0).windows(2) {
                m.bar(s[0], s[1], 60.0, 240.0);
            }
        }
    }
    for (on, x) in [(*rail_left, RAIL / 2.0 - hw), (*rail_right, hw - RAIL / 2.0)] {
        if on {
            railing(&mut m, &at(x, 0.0), STAIR_RAIL, Infill::Balusters, lod);
        }
    }
    m
}

// ---------------------------------------------------------------- railings

pub fn railing_plan(w: &DAffine3, obj: &Object, _style: &PlanStyle) -> Vec<PlanPrim> {
    let ObjectKind::Railing { path, .. } = &obj.kind else { return Vec::new() };
    let line: Vec<P2> = path.iter().map(|p| to_plan_2d(w, *p)).collect();
    if line.len() < 2 {
        return Vec::new();
    }
    let mut band = offset_polyline(&line, RAIL / 2.0);
    band.extend(offset_polyline(&line, -RAIL / 2.0).into_iter().rev());
    vec![PlanPrim::Polyline { points: band, closed: true, line: LineClass::Thin }]
}

pub fn railing_mesh(obj: &Object, lod: Lod) -> Mesh {
    let ObjectKind::Railing { path, height, infill } = &obj.kind else { return Mesh::empty() };
    let mut m = Mesh::empty();
    m.set_material(MaterialClass::Timber);
    let line: Vec<DVec3> = path.iter().map(|p| DVec3::new(p[0], p[1], 0.0)).collect();
    railing(&mut m, &line, *height, *infill, lod);
    m
}

/// A railing along `line` (its foot): handrail, posts and infill, `height` to the top
/// of the handrail. Used level by railings and pitched by stairs. Away from full detail
/// the infill is left out.
fn railing(m: &mut Mesh, line: &[DVec3], height: f64, infill: Infill, lod: Lod) {
    let up = |z: f64| DVec3::Z * z;
    let top = (height - RAIL).max(1.0);
    for s in line.windows(2) {
        let (a, b) = (s[0], s[1]);
        let flat = (b - a).truncate().length();
        if flat < 1.0 {
            continue;
        }
        m.bar(a + up(height - RAIL / 2.0), b + up(height - RAIL / 2.0), RAIL, RAIL);
        let stick = |m: &mut Mesh, t: f64, size: f64, foot: f64| {
            let p = a.lerp(b, t);
            let half = DVec3::new(size / 2.0, size / 2.0, 0.0);
            m.cuboid(p - half + up(foot), p + half + up(top));
        };
        let bays = (flat / POST_SPACING).ceil().max(1.0);
        for i in 0..=bays as usize {
            stick(m, i as f64 / bays, POST, 0.0);
        }
        if lod != Lod::Full {
            continue;
        }
        let foot = 100.0_f64.min(top / 2.0);
        match infill {
            Infill::None => {}
            Infill::Balusters => {
                m.bar(a + up(foot), b + up(foot), BALUSTER.0 * 2.0, BALUSTER.0 * 2.0);
                let n = (flat / BALUSTER.1).ceil();
                for i in 1..n as usize {
                    stick(m, i as f64 / n, BALUSTER.0, foot);
                }
            }
            Infill::Bars => {
                let n = ((top - foot) / 150.0).ceil().max(1.0);
                for i in 0..n as usize {
                    let z = foot + (top - foot) * i as f64 / n;
                    m.bar(a + up(z), b + up(z), BALUSTER.0, BALUSTER.0 * 2.0);
                }
            }
        }
    }
}

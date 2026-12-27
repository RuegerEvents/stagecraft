//! Parametric library geometry in local millimetres. Cabinets face downstage.
use super::to_plan_2d;
use crate::{FillClass, LineClass as Line, MaterialClass as Mat, Mesh, PlanPrim};
use glam::{DAffine3, DVec3 as V};
use stagecraft_core::props::Preset;

fn feet(x: f64, y: f64) -> [V; 3] {
    [90_f64, 210., 330.].map(|a| V::new(x * a.to_radians().cos(), y * a.to_radians().sin(), 0.))
}
pub(super) fn plan(w: &DAffine3, p: &Preset, [width, depth, _]: [f64; 3]) -> Vec<PlanPrim> {
    let (x, y) = (width / 2., depth / 2.);
    let at = |a, b| to_plan_2d(w, [a, b]);
    let line = |a, b| PlanPrim::line(vec![a, b], Line::Medium);
    let circle =
        |radius| PlanPrim::Circle { center: at(0., 0.), radius, fill: Some(FillClass::Body), line: Some(Line::Medium) };
    match p.category {
        "Stands" => {
            let mut out = vec![circle(x.min(25.))];
            if p.key != "pole" {
                for f in feet(x.min(y), y) {
                    out.push(line(at(0., 0.), at(f.x, f.y)));
                }
            }
            if p.key == "tbar" {
                out.push(line(at(-x, 0.), at(x, 0.)));
            }
            out
        }
        "Decor" => vec![
            circle(x * 0.42),
            PlanPrim::Polyline {
                points: (0..48)
                    .map(|i| {
                        let a = i as f64 * std::f64::consts::TAU / 48.;
                        let r = 0.93 + 0.07 * (a * 8.).cos();
                        at(x * r * a.cos(), y * r * a.sin())
                    })
                    .collect(),
                closed: true,
                line: Line::Thin,
            },
        ],
        "Furniture" | "Equipment" => {
            let mut out = vec![PlanPrim::Polygon {
                points: vec![at(-x, -y), at(x, -y), at(x, y), at(-x, y)],
                line: Some(Line::Medium),
                fill: FillClass::Body,
            }];
            match p.key {
                "chair" => out.push(line(at(-x, 0.82 * y), at(x, 0.82 * y))),
                "lectern" => out.push(line(at(-x * 0.9, 0.88 * y), at(x * 0.9, 0.88 * y))),
                "flight_case" => {
                    for a in [-0.94 * x, 0.94 * x] {
                        out.push(line(at(a, -y), at(a, y)));
                    }
                }
                _ => {}
            }
            out
        }
        _ => vec![
            PlanPrim::Polygon {
                points: vec![at(-x, -y), at(x, -y), at(x, y), at(-x, y)],
                line: Some(Line::Medium),
                fill: FillClass::Body,
            },
            line(at(-x, -0.8 * y), at(x, -0.8 * y)),
        ],
    }
}
/// A solid fabric grille stays legible at hall scale. Thin repeating ribs alias
/// in projection. Tile the baffle once, including the bevel and flush badge.
pub(super) fn grille(m: &mut Mesh, left: V, right: V, top_left: V) {
    let u = right - left;
    let v = top_left - left;
    let short = u.length().min(v.length());
    let inset = u.cross(v).normalize_or_zero() * (short * 0.012).min(5.);
    let point = |x: f64, y: f64| left + u * x + v * y;
    let outer = [left, right, right + v, top_left];
    let inner = [(0.04, 0.04), (0.96, 0.04), (0.96, 0.96), (0.04, 0.96)].map(|(x, y)| point(x, y) - inset);
    m.set_material(Mat::Fixture);
    for i in 0..4 {
        let j = (i + 1) % 4;
        m.quad(outer[i], outer[j], inner[j], inner[i]);
    }
    let mut panel = |x0, x1, y0, y1, material| {
        m.set_material(material);
        m.quad(point(x0, y0) - inset, point(x1, y0) - inset, point(x1, y1) - inset, point(x0, y1) - inset);
    };
    panel(0.04, 0.96, 0.04, 0.09, Mat::Masking);
    panel(0.04, 0.46, 0.09, 0.13, Mat::Masking);
    panel(0.54, 0.96, 0.09, 0.13, Mat::Masking);
    panel(0.04, 0.96, 0.13, 0.96, Mat::Masking);
    panel(0.46, 0.54, 0.09, 0.13, Mat::Metal);
}

pub(super) fn mesh(p: &Preset, [width, depth, h]: [f64; 3]) -> Mesh {
    let mut m = Mesh::empty();
    let (x, y) = (width / 2., depth / 2.);
    let z = |v| V::Z * v;
    m.set_material(Mat::Fixture);
    match p.category {
        "Furniture" if p.key == "lectern" => {
            m.set_material(Mat::Metal);
            m.cuboid(V::new(-x * 0.93, -y * 0.95, 0.), V::new(x * 0.93, y * 0.95, h * 0.03));
            m.set_material(Mat::Deck);
            m.cuboid(V::new(-x * 0.69, -y * 0.6, h * 0.03), V::new(x * 0.69, -y * 0.48, h * 0.96));
            for a in [-x * 0.64, x * 0.64] {
                m.cuboid(V::new(a - x * 0.05, -y * 0.48, h * 0.03), V::new(a + x * 0.05, y * 0.4, h * 0.96));
            }
            m.cuboid(V::new(-x, -y, h * 0.96), V::new(x, y, h * 0.985));
            m.cuboid(V::new(-x * 0.9, y * 0.88, h * 0.985), V::new(x * 0.9, y * 0.95, h));
        }
        "Furniture" => {
            let chair = p.key == "chair";
            let seat = if chair { 0.53 * h } else { h };
            let base = seat - if chair { 0.07 * h } else { 0.045 * h };
            let radius = x.min(y) * 0.055;
            m.set_material(Mat::Metal);
            for a in [-x * 0.88, x * 0.88] {
                // A chair's rear legs carry the back and run up inside it.
                for b in [-y * 0.86, y * if chair { 0.91 } else { 0.86 }] {
                    let foot = V::new(a, b, 0.);
                    m.tube(foot, foot + z(if chair && b > 0. { h * 0.8 } else { base }), radius, 12);
                }
            }
            m.set_material(if chair { Mat::Fixture } else { Mat::Deck });
            m.cuboid(V::new(-x, -y, base), V::new(x, y, seat));
            if chair {
                m.cuboid(V::new(-x, y * 0.82, h * 0.68), V::new(x, y, h));
            }
        }
        "Equipment" => {
            // Road case with casters, reinforced edges, removable lid and latches.
            let r = (h * 0.075).min(x.min(y) * 0.11);
            let edge = (x.min(y) * 0.055).min(h * 0.05);
            let base = 2.5 * r;
            m.cuboid(V::new(-x + edge, -y + edge, base), V::new(x - edge, y - edge, h));
            for a in [-x * 0.8, x * 0.8] {
                for b in [-y * 0.76, y * 0.76] {
                    let hub = V::new(a, b, r);
                    m.tube(hub - V::X * r * 0.4, hub + V::X * r * 0.4, r, 16);
                    m.cuboid(hub - V::splat(r * 0.42), hub + V::new(r * 0.42, r * 0.42, 1.5 * r));
                }
            }
            m.set_material(Mat::Metal);
            for a in [-x, x - edge] {
                for b in [-y, y - edge] {
                    m.cuboid(V::new(a, b, base), V::new(a + edge, b + edge, h));
                }
            }
            for level in [base, h * 0.73, h - edge] {
                // Rails end at the corner posts. A solid plate here would overlap
                // the entire lid and fight its surface in the depth buffer.
                for side in [-y, y - edge] {
                    m.cuboid(V::new(-x + edge, side, level), V::new(x - edge, side + edge, level + edge));
                }
                for side in [-x, x - edge] {
                    m.cuboid(V::new(side, -y + edge, level), V::new(side + edge, y - edge, level + edge));
                }
            }
            for a in [-x * 0.61, x * 0.61] {
                m.cuboid(V::new(a - edge * 2., -y, h * 0.65), V::new(a + edge * 2., -y + edge * 1.1, h * 0.83));
            }
        }
        "Stands" => {
            if p.key == "pole" {
                m.tube(V::ZERO, z(h), x, 16);
                return m;
            }
            for f in feet(x.min(y), y) {
                m.tube(f + z(17.), z(h * 0.26), 16., 10);
                m.tube(f * 0.65 + z(h * 0.091), z(h * 0.075), 7., 8);
                m.tube(f, f + z(35.), 21., 10);
            }
            m.tube(z(h * 0.05), z(h * 0.56), 25., 16);
            m.tube(z(h * 0.54), z(h * 0.58), 34., 16);
            m.set_material(Mat::Metal);
            m.tube(z(h * 0.58), z(h), 17.5, 16);
            if p.key == "tbar" {
                m.tube(z(h) - V::X * x, z(h) + V::X * x, 19., 12);
            }
            if p.key == "crank" {
                let c = z(h * 0.4);
                m.cuboid(c + V::new(0., -50., -85.), c + V::new(125., 50., 85.));
                m.tube(c + V::new(80., -60., 0.), c + V::new(80., -60., -180.), 10., 8);
                m.tube(c + V::new(80., -60., -180.), c + V::new(80., -165., -180.), 16., 10);
            }
        }
        "Decor" => {
            m.tube(V::ZERO, z(h * 0.24), x * 0.39, 28);
            m.tube(z(h * 0.22), z(h * 0.25), x * 0.42, 28);
            m.tint = Some([54, 117, 63]);
            m.set_material(Mat::Curtain);
            for i in 0..28 {
                let a = i as f64 * 2.39996;
                let t = i as f64 / 27.;
                let r = 1. - 0.84 * t;
                let start = z(h * 0.24);
                let mid = V::new(x * a.cos(), y * a.sin(), 0.) * r * 0.51 + z(h * (0.52 + 0.39 * t));
                let tip = V::new(x * a.cos(), y * a.sin(), 0.) * r + z(h * (0.36 + 0.64 * t));
                let side = V::new(-a.sin() * x, a.cos() * y, 0.) * 0.13;
                m.tube(start, mid, x * 0.012, 6);
                for s in [-side, side] {
                    let ridge = mid + z(0.035 * h);
                    m.quad(start, mid + s, tip, ridge);
                    m.quad(ridge, tip, mid + s, start);
                }
            }
        }
        _ => {
            let monitor = p.key == "monitor";
            let top = p.key.starts_with("top");
            let front = if monitor { 0.35 * y } else { -0.96 * y };
            let rear = if top { 0.73 * x } else { 0.94 * x };
            // Wedge monitors have a tilted baffle; upright tops taper toward the rear.
            let ring = |fy, level| {
                [
                    V::new(-0.94 * x, fy, level),
                    V::new(0.94 * x, fy, level),
                    V::new(rear, y, level),
                    V::new(-rear, y, level),
                ]
            };
            let bottom = ring(-0.96 * y, 0.);
            let lid = ring(front, h);
            m.quad(bottom[3], bottom[2], bottom[1], bottom[0]);
            m.quad(lid[0], lid[1], lid[2], lid[3]);
            for i in 1..4 {
                let j = (i + 1) % 4;
                m.quad(bottom[i], bottom[j], lid[j], lid[i]);
            }
            if top {
                m.tube(V::ZERO, -V::Z * 2., x * 0.22, 20);
            }
            for side in [-1., 1.] {
                let c = V::X * side * x * 0.945 + z(h * 0.49) + V::Y * y * 0.22;
                for dy in [-0.24, 0.24] {
                    let end = c + V::Y * y * dy;
                    m.tube(end, end - V::X * side * x * 0.27, x * 0.04, 8);
                }
                m.tube(c - V::Y * y * 0.24, c + V::Y * y * 0.24, x * 0.055, 10);
            }
            grille(&mut m, bottom[0], bottom[1], lid[0]);
        }
    }
    m
}

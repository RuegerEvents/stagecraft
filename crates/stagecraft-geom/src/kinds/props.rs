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

/// A rounded rectangle seen from above, counter-clockwise: points and outward directions.
/// `sides` are the extra points along x and y, so that rings of one body match.
fn ring([x0, x1]: [f64; 2], [y0, y1]: [f64; 2], r: f64, z: f64, sides: [usize; 2]) -> Vec<(V, V)> {
    const ARC: usize = 3;
    let r = r.min((x1 - x0) / 2.).min((y1 - y0) / 2.);
    let mut out: Vec<(V, V)> = Vec::new();
    for (k, (cx, cy)) in
        [(x1 - r, y1 - r), (x0 + r, y1 - r), (x0 + r, y0 + r), (x1 - r, y0 + r)].into_iter().enumerate()
    {
        let corner = |i: usize| {
            let a = (k as f64 + i as f64 / ARC as f64) * std::f64::consts::FRAC_PI_2;
            let n = V::new(a.cos(), a.sin(), 0.);
            (V::new(cx, cy, z) + n * r, n)
        };
        out.extend((0..=ARC).map(corner));
        let (from, normal) = corner(ARC);
        let to = match k {
            0 => V::new(x0 + r, y1, z),
            1 => V::new(x0, y0 + r, z),
            2 => V::new(x1 - r, y0, z),
            _ => V::new(x1, y1 - r, z),
        };
        // The side after this corner: along x, y, x, y.
        let n = sides[k % 2];
        out.extend((1..=n).map(|i| (from.lerp(to, i as f64 / (n + 1) as f64), normal)));
    }
    out
}

fn points(ring: Vec<(V, V)>) -> Vec<V> {
    ring.into_iter().map(|(p, _)| p).collect()
}

/// A wooden frame with an upholstered seat and back. Faces downstage.
fn chair(m: &mut Mesh, x: f64, y: f64, h: f64) {
    let leg = x.min(y) * 0.14;
    let seat = h * 0.535;
    m.set_material(Mat::Timber);
    for a in [-x, x - leg] {
        m.cuboid(V::new(a, -y, 0.), V::new(a + leg, -y + leg, h * 0.485));
        // The rear legs carry the back.
        m.cuboid(V::new(a, y - leg, 0.), V::new(a + leg, y, h));
    }
    let in_ = leg * 0.25;
    m.cuboid(V::new(-x + in_, -y + in_, h * 0.42), V::new(x - in_, y - in_, h * 0.48));
    m.cuboid(V::new(-x + leg, y - leg * 0.8, h * 0.93), V::new(x - leg, y - leg * 0.2, h * 0.985));
    m.set_material(Mat::Curtain);
    m.tint = Some([0x74, 0x66, 0x5a]);
    let cushion = |inset: f64, z: f64| {
        points(ring([-x + inset, x - inset], [-y - 2. + inset, y - leg - 2. - inset], 26., z, [1, 1]))
    };
    let soft = (seat - h * 0.485) * 0.45;
    m.loft(&[
        cushion(3., h * 0.48),
        cushion(3., seat - soft),
        cushion(3. + soft * 0.35, seat - soft * 0.3),
        cushion(3. + soft, seat),
    ]);
    let back = |inset: f64, z: f64| {
        let thin = inset.min(leg * 0.3);
        points(ring(
            [-x + leg + inset, x - leg - inset],
            [y - leg * 1.15 + thin, y - leg * 0.05 - thin],
            leg * 0.5,
            z,
            [1, 0],
        ))
    };
    m.loft(&[back(9., h * 0.62), back(0., h * 0.64), back(0., h * 0.89), back(9., h * 0.91)]);
}

/// A stretch cover down to the floor, taut between the feet, so its hem rises between them.
fn chair_cover(m: &mut Mesh, x: f64, y: f64, h: f64, color: [u8; 3]) {
    m.set_material(Mat::Masking);
    m.tint = Some(color);
    let seat = h * 0.53;
    // Half width, front and rear edge, corner radius, height.
    let at = |w: f64, front: f64, rear: f64, r: f64, z: f64| {
        points(ring([-x * w, x * w], [y * front, y * rear], r, z, [3, 3]))
    };
    let mut hem = at(1., -1., 1., 34., 0.);
    for p in &mut hem {
        let along = ((p.x / x).abs().min((p.y / y).abs()) / 0.88).min(1.);
        p.z = h * 0.075 * (1. - along * along);
    }
    m.loft(&[
        hem,
        at(0.975, -0.975, 0.975, 36., h * 0.1),
        at(0.93, -0.95, 0.93, 40., h * 0.3),
        at(0.95, -0.98, 0.92, 40., seat - 26.),
        at(0.94, -0.97, 0.92, 40., seat - 9.),
        at(0.90, -0.92, 0.92, 34., seat),
        // The seat: its front half moves back to the backrest.
        at(0.88, 0.66, 0.92, 24., seat + 5.),
        at(0.86, 0.71, 0.92, 24., seat + 34.),
        at(0.89, 0.75, 0.96, 24., h * 0.76),
        at(0.92, 0.78, 1., 24., h - 60.),
        at(0.89, 0.79, 0.995, 22., h - 24.),
        at(0.83, 0.81, 0.98, 18., h - 6.),
        at(0.76, 0.84, 0.95, 12., h),
    ]);
}

/// A cloth hanging over the edge in soft folds, longest at the corners.
fn tablecloth(m: &mut Mesh, x: f64, y: f64, h: f64, color: [u8; 3]) {
    m.set_material(Mat::Masking);
    m.tint = Some(color);
    let drop = (h * 0.42).min(320.);
    let fold = 270.;
    let sides = [x, y].map(|half| ((2. * half / fold).round().max(1.) * 6.) as usize - 1);
    // Folds deepen towards the hem and stay inside the table's outline.
    let at = |inset: f64, down: f64, depth: f64| -> Vec<V> {
        ring([-x + inset, x - inset], [-y + inset, y - inset], 30., h - down, sides)
            .into_iter()
            .map(|(p, n)| {
                let along = if n.x.abs() > n.y.abs() { p.y / y } else { p.x / x };
                let half = if n.x.abs() > n.y.abs() { y } else { x };
                let turns = (2. * half / fold).round().max(1.);
                let wave = 0.5 - 0.5 * (along * turns * std::f64::consts::PI + turns * std::f64::consts::PI).cos();
                let corner = ((p.x / x).abs().min((p.y / y).abs()) - 0.8).max(0.) / 0.2;
                p - n * depth * 26. * wave - V::Z * depth * corner * corner * 46.
            })
            .collect()
    };
    m.loft(&[
        // The inside keeps its distance to the outside, so the folds never cross.
        at(8., 10., 0.),
        at(6., drop * 0.14, 0.12),
        at(7., drop * 0.55, 0.6),
        at(9., drop, 1.),
        at(3., drop, 1.),
        at(1., drop * 0.55, 0.6),
        at(0., drop * 0.14, 0.12),
        at(2., 6., 0.),
        at(10., 0., 0.),
    ]);
}

/// `cover`: the colour of the fabric cover it wears ([`stagecraft_core::props::cover`]).
pub(super) fn mesh(p: &Preset, [width, depth, h]: [f64; 3], cover: Option<[u8; 3]>) -> Mesh {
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
        "Furniture" if p.key == "chair" => match cover {
            Some(color) => chair_cover(&mut m, x, y, h, color),
            None => chair(&mut m, x, y, h),
        },
        "Furniture" => {
            let top = h * 0.955;
            let leg = x.min(y) * 0.055;
            m.set_material(Mat::Metal);
            for a in [-x * 0.88, x * 0.88] {
                for b in [-y * 0.86, y * 0.86] {
                    m.tube(V::new(a, b, 0.), V::new(a, b, top), leg, 12);
                }
                m.bar(V::new(a, -y * 0.86, top - leg), V::new(a, y * 0.86, top - leg), leg, leg * 1.8);
            }
            for b in [-y * 0.86, y * 0.86] {
                m.bar(V::new(-x * 0.88, b, top - leg), V::new(x * 0.88, b, top - leg), leg, leg * 1.8);
            }
            match cover {
                Some(color) => tablecloth(&mut m, x, y, h, color),
                None => {
                    m.set_material(Mat::Timber);
                    m.cuboid(V::new(-x, -y, top), V::new(x, y, h));
                }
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

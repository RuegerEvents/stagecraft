//! Sloped ceilings (roofs) and the dormers in them. Dormers sit on the outline the way
//! openings sit on a wall: by a distance along it, checked here, and `stagecraft-geom`
//! builds the ones that fit into the mesh and the plan.

use crate::model::{Dormer, P2, Slope};

impl Slope {
    /// Height above the placement's z at a plan point, mm.
    pub fn rise(&self, p: P2) -> f64 {
        let (s, c) = self.direction.to_radians().sin_cos();
        ((p[0] - self.pivot[0]) * c + (p[1] - self.pivot[1]) * s) * self.angle.to_radians().tan()
    }
}

/// The underside of a ceiling at a plan point, mm above its placement's z.
pub fn underside(slope: Option<&Slope>, p: P2) -> f64 {
    slope.map_or(0.0, |s| s.rise(p))
}

/// A dormer that fits, in the ceiling's plan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedDormer {
    /// Index into the ceiling's `dormers`.
    pub index: usize,
    /// The outline edge it stands on (from corner `edge` to the next one).
    pub edge: usize,
    /// Ends of the base on the outline, in the outline's order.
    pub a: P2,
    pub b: P2,
    /// Middle of the base: the gable's peak is above it.
    pub mid: P2,
    /// Where the ridge runs into the roof.
    pub apex: P2,
}

/// The outline without repeated points (a repeated first point at the end dropped).
pub fn ring(outline: &[P2]) -> Vec<P2> {
    let mut pts: Vec<P2> = Vec::with_capacity(outline.len());
    for p in outline {
        if pts.last().is_none_or(|q| dist(*q, *p) > 1e-6) {
            pts.push(*p);
        }
    }
    while pts.len() > 1 && dist(pts[0], pts[pts.len() - 1]) < 1e-6 {
        pts.pop();
    }
    pts
}

/// Where each dormer lies, or why it does not fit. Later dormers that overlap an
/// earlier one do not fit.
pub fn place(outline: &[P2], dormers: &[Dormer]) -> Vec<Result<PlacedDormer, String>> {
    let pts = ring(outline);
    let mut taken: Vec<PlacedDormer> = Vec::new();
    dormers
        .iter()
        .enumerate()
        .map(|(index, d)| {
            let r = fit(&pts, index, d, &taken);
            if let Ok(p) = r {
                taken.push(p);
            }
            r
        })
        .collect()
}

fn fit(pts: &[P2], index: usize, d: &Dormer, taken: &[PlacedDormer]) -> Result<PlacedDormer, String> {
    if ![d.at, d.width, d.depth, d.height].iter().all(|v| v.is_finite())
        || d.width <= 0.0
        || d.depth <= 0.0
        || d.height <= 0.0
    {
        return Err("width, depth and height must be above 0".into());
    }
    let n = pts.len();
    let (from, to) = (d.at - d.width / 2.0, d.at + d.width / 2.0);
    let mut start = 0.0;
    for edge in 0..n {
        let (p, q) = (pts[edge], pts[(edge + 1) % n]);
        let len = dist(p, q);
        if from < start - 1e-6 || from >= start + len {
            start += len;
            continue;
        }
        // The notch keeps a sliver of edge on both sides, so the ring stays simple.
        if from < start + CLEAR || to > start + len - CLEAR {
            return Err(format!(
                "its base ({from:.0}–{to:.0} mm along the outline) must lie inside one edge ({:.0}–{:.0} mm)",
                start + CLEAR,
                start + len - CLEAR
            ));
        }
        let u = [(q[0] - p[0]) / len, (q[1] - p[1]) / len];
        let inward = if area2(pts) > 0.0 { [-u[1], u[0]] } else { [u[1], -u[0]] };
        let on = |s: f64| [p[0] + u[0] * (s - start), p[1] + u[1] * (s - start)];
        let mid = on(d.at);
        let apex = [mid[0] + inward[0] * d.depth, mid[1] + inward[1] * d.depth];
        let placed = PlacedDormer { index, edge, a: on(from), b: on(to), mid, apex };
        let sides = [(placed.a, apex), (placed.b, apex)];
        if !inside(pts, apex)
            || (0..n).any(|i| i != edge && sides.iter().any(|s| cross(s.0, s.1, pts[i], pts[(i + 1) % n])))
        {
            return Err("it reaches past the outline".into());
        }
        if let Some(t) = taken.iter().find(|t| overlap(t, &placed)) {
            return Err(format!("it overlaps dormer {}", t.index));
        }
        return Ok(placed);
    }
    Err(format!("{:.0} mm along the outline is past its end ({start:.0} mm)", from.max(0.0)))
}

/// Edge kept free on both sides of a dormer's base, mm.
const CLEAR: f64 = 1.0;

/// The outline with the plan triangle of every placed dormer cut out of it.
pub fn notched(outline: &[P2], placed: &[PlacedDormer]) -> Vec<P2> {
    let pts = ring(outline);
    let mut out = Vec::with_capacity(pts.len() + 3 * placed.len());
    for (i, p) in pts.iter().enumerate() {
        out.push(*p);
        let mut on: Vec<&PlacedDormer> = placed.iter().filter(|d| d.edge == i).collect();
        on.sort_by(|x, y| dist(*p, x.a).total_cmp(&dist(*p, y.a)));
        for d in on {
            out.extend([d.a, d.apex, d.b]);
        }
    }
    out
}

/// Distance along the outline of the point on it nearest to `p`.
pub fn project(outline: &[P2], p: P2) -> Option<f64> {
    let mut closed = ring(outline);
    closed.push(*closed.first()?);
    crate::wall::project(&closed, p)
}

fn overlap(a: &PlacedDormer, b: &PlacedDormer) -> bool {
    let (ta, tb) = ([a.a, a.apex, a.b], [b.a, b.apex, b.b]);
    let edges = |t: [P2; 3]| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])];
    edges(ta).iter().any(|x| edges(tb).iter().any(|y| cross(x.0, x.1, y.0, y.1)))
        || inside(&ta, b.apex)
        || inside(&tb, a.apex)
        // On the same edge the bases are collinear, which `cross` does not count.
        || (a.edge == b.edge && {
            let (r, s) = (dist(a.a, a.b) + dist(b.a, b.b), dist(a.mid, b.mid) * 2.0);
            s < r + 2.0 * CLEAR
        })
}

fn dist(a: P2, b: P2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn area2(p: &[P2]) -> f64 {
    (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum()
}

fn side(a: P2, b: P2, p: P2) -> f64 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

/// Do the segments a–b and c–d cross in their insides?
fn cross(a: P2, b: P2, c: P2, d: P2) -> bool {
    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

fn inside(poly: &[P2], p: P2) -> bool {
    let n = poly.len();
    let mut odd = false;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            odd = !odd;
        }
    }
    odd
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOF: [P2; 4] = [[0.0, 0.0], [10000.0, 0.0], [10000.0, 6000.0], [0.0, 6000.0]];

    fn dormer(at: f64) -> Dormer {
        Dormer { at, width: 2000.0, depth: 3000.0, height: 1500.0 }
    }

    #[test]
    fn a_slope_rises_in_its_direction_from_its_pivot() {
        let s = Slope { angle: 45.0, direction: 90.0, pivot: [0.0, 1000.0] };
        assert!((s.rise([500.0, 3000.0]) - 2000.0).abs() < 1e-6);
        assert!((s.rise([500.0, 0.0]) + 1000.0).abs() < 1e-6);
    }

    #[test]
    fn dormers_stand_inside_one_edge_and_do_not_overlap() {
        let r = place(&ROOF, &[dormer(2000.0), dormer(3500.0), dormer(9500.0), dormer(5000.0)]);
        let p = r[0].clone().unwrap();
        assert_eq!((p.edge, p.a, p.b, p.apex), (0, [1000.0, 0.0], [3000.0, 0.0], [2000.0, 3000.0]));
        assert!(r[1].as_ref().unwrap_err().contains("overlaps dormer 0"));
        assert!(r[2].as_ref().unwrap_err().contains("inside one edge"));
        assert!(r[3].is_ok());
        assert_eq!(notched(&ROOF, &[p]).len(), 7);
        assert_eq!(project(&ROOF, [10200.0, 2000.0]), Some(12000.0));
        // The same roof drawn clockwise: the dormer still points into it.
        let mut cw = ROOF.to_vec();
        cw.reverse();
        let at = project(&cw, [5000.0, 0.0]).unwrap();
        assert_eq!(place(&cw, &[dormer(at)])[0].clone().unwrap().apex, [5000.0, 3000.0]);
        let deep = Dormer { depth: 7000.0, ..dormer(5000.0) };
        assert!(place(&ROOF, &[deep])[0].as_ref().unwrap_err().contains("past the outline"));
    }
}

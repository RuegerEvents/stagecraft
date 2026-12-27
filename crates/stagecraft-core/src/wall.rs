//! Where a wall's openings lie: which straight stretch of the centre line, how far
//! along it, and whether they fit (inside one stretch, clear of the corner mitres,
//! not overlapping, below the wall's top). Commands check with it; `stagecraft-geom`
//! cuts the openings it accepts into the plan and the mesh.

use crate::model::{Opening, P2};

/// A wall's centre line as drawn: repeated points dropped; a path whose last point
/// meets its first is a ring (`closed`, the last point removed).
pub fn centre_line(path: &[P2]) -> (Vec<P2>, bool) {
    let mut pts: Vec<P2> = Vec::with_capacity(path.len());
    for p in path {
        if pts.last().is_none_or(|q| dist(*q, *p) > 1e-6) {
            pts.push(*p);
        }
    }
    let closed = pts.len() > 3 && dist(pts[0], pts[pts.len() - 1]) < 1e-6;
    if closed {
        pts.pop();
    }
    (pts, closed)
}

/// A wall's top edge: level, or straight lines between [distance, height] points.
#[derive(Clone, Copy, Debug)]
pub struct Top<'a> {
    height: f64,
    points: &'a [P2],
}

impl<'a> Top<'a> {
    pub fn new(height: f64, points: &'a [P2]) -> Self {
        Self { height, points }
    }

    /// Height just before `d` mm along the wall (steps have two heights).
    pub fn before(&self, d: f64) -> f64 {
        let i = self.points.partition_point(|p| p[0] < d - 1e-6);
        self.between(i, d)
    }

    /// Height just after `d` mm along the wall.
    pub fn after(&self, d: f64) -> f64 {
        let i = self.points.partition_point(|p| p[0] <= d + 1e-6);
        self.between(i, d)
    }

    /// The height at `d` on the line that ends in point `i`.
    fn between(&self, i: usize, d: f64) -> f64 {
        match (i.checked_sub(1).and_then(|j| self.points.get(j)), self.points.get(i)) {
            (Some(a), Some(b)) => a[1] + (b[1] - a[1]) * ((d - a[0]) / (b[0] - a[0]).max(1e-9)).clamp(0.0, 1.0),
            (Some(p), None) | (None, Some(p)) => p[1],
            (None, None) => self.height,
        }
    }

    /// Distances where the edge bends or steps.
    pub fn breaks(&self) -> impl Iterator<Item = f64> + 'a {
        self.points.iter().map(|p| p[0])
    }

    /// The lowest height between two distances.
    pub fn lowest(&self, a: f64, b: f64) -> f64 {
        let inside = self.points.iter().filter(|p| p[0] > a && p[0] < b).map(|p| p[1]);
        inside.fold(self.after(a).min(self.before(b)), f64::min)
    }

    /// Why these points make no top edge, if so.
    pub fn check(points: &[P2]) -> Result<(), String> {
        if points.iter().flatten().any(|v| !v.is_finite()) || points.iter().any(|p| p[1] <= 0.0) {
            return Err("every height of a wall's top must be above 0 mm".into());
        }
        if points.windows(2).any(|w| w[1][0] < w[0][0]) {
            return Err("the points of a wall's top must run along the wall from its first point".into());
        }
        if points.windows(3).any(|w| w[2][0] - w[0][0] < 1.0) {
            return Err("at most two points of a wall's top may share a distance (a step)".into());
        }
        Ok(())
    }
}

fn dist(a: P2, b: P2) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// One straight stretch of the centre line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    pub from: P2,
    pub to: P2,
    /// Distance along the path where it starts, mm.
    pub start: f64,
    pub length: f64,
    /// How far the mitre at each end reaches into the stretch on the wall's faces, mm.
    pub mitre: [f64; 2],
}

/// The stretches of a centre line (see [`centre_line`]).
pub fn stretches(pts: &[P2], closed: bool, thickness: f64) -> Vec<Stretch> {
    let n = pts.len();
    if n < 2 {
        return Vec::new();
    }
    let segs = if closed { n } else { n - 1 };
    let dir = |i: usize| {
        let (a, b) = (pts[i % n], pts[(i + 1) % n]);
        let l = dist(a, b).max(1e-12);
        [(b[0] - a[0]) / l, (b[1] - a[1]) / l]
    };
    // Reach of the mitre where stretch i-1 meets stretch i.
    let reach = |i: usize| {
        let (d0, d1) = (dir(i + segs - 1), dir(i));
        let cos = (d0[0] * d1[0] + d0[1] * d1[1]).clamp(-1.0, 1.0);
        let half = cos.acos() / 2.0;
        (thickness / 2.0 * half.tan().abs()).min(2.0 * thickness)
    };
    let mut out = Vec::with_capacity(segs);
    let mut start = 0.0;
    for i in 0..segs {
        let (from, to) = (pts[i], pts[(i + 1) % n]);
        let length = dist(from, to);
        let m0 = if closed || i > 0 { reach(i) } else { 0.0 };
        let m1 = if closed || i + 1 < segs { reach(i + 1) } else { 0.0 };
        out.push(Stretch { from, to, start, length, mitre: [m0, m1] });
        start += length;
    }
    out
}

/// An opening that fits, in the frame of its stretch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Index into the wall's `openings`.
    pub index: usize,
    /// Index into [`stretches`].
    pub stretch: usize,
    /// Start and end along the stretch, mm from its first point.
    pub a: f64,
    pub b: f64,
    /// Bottom and top above the wall's base, mm (top at most the wall height).
    pub sill: f64,
    pub top: f64,
}

/// Where each opening lies, or why it does not fit. Later openings that overlap an
/// earlier one do not fit.
pub fn place(path: &[P2], top: Top, thickness: f64, openings: &[Opening]) -> Vec<Result<Placed, String>> {
    let (pts, closed) = centre_line(path);
    let st = stretches(&pts, closed, thickness);
    let mut taken: Vec<Placed> = Vec::new();
    openings
        .iter()
        .enumerate()
        .map(|(index, o)| {
            let r = fit(&st, top, index, o, &taken);
            if let Ok(p) = r {
                taken.push(p);
            }
            r
        })
        .collect()
}

fn fit(st: &[Stretch], top: Top, index: usize, o: &Opening, taken: &[Placed]) -> Result<Placed, String> {
    let ok = |v: f64| v.is_finite();
    if !(ok(o.at) && ok(o.width) && ok(o.height) && ok(o.sill)) || o.width <= 0.0 || o.height <= 0.0 || o.sill < 0.0 {
        return Err("width and height must be above 0, sill 0 or more".into());
    }
    if let Some(d) = o.door
        && !(1..=2).contains(&d.leaves)
    {
        return Err("a door has 1 or 2 leaves".into());
    }
    let (s0, s1) = o.span();
    let height = top.lowest(s0, s1);
    if o.sill >= height {
        return Err(format!("the sill ({} mm) is not below the wall's top ({height:.0} mm)", o.sill));
    }
    let Some((i, s)) = st.iter().enumerate().find(|(_, s)| s0 >= s.start - 1e-6 && s0 < s.start + s.length) else {
        return Err(format!("{:.0} mm along the wall is past its end", s0.max(0.0)));
    };
    let (a, b) = (s0 - s.start, s1 - s.start);
    let clear = 1.0;
    if a < s.mitre[0] + clear || b > s.length - s.mitre[1] - clear {
        return Err(format!(
            "the opening ({:.0}–{:.0} mm along the wall) must lie on one straight stretch ({:.0}–{:.0} mm), clear of its corners",
            s0,
            s1,
            s.start + s.mitre[0] + clear,
            s.start + s.length - s.mitre[1] - clear
        ));
    }
    let steps = top.breaks().filter(|d| (top.before(*d) - top.after(*d)).abs() > 1e-6);
    if let Some(d) = steps.into_iter().find(|d| (d - s0).abs() < clear || (d - s1).abs() < clear) {
        return Err(format!("its side lies on the step in the wall's top at {d:.0} mm"));
    }
    if let Some(t) = taken.iter().find(|t| t.stretch == i && a < t.b + clear && b > t.a - clear) {
        return Err(format!("it overlaps opening {}", t.index));
    }
    Ok(Placed { index, stretch: i, a, b, sill: o.sill, top: (o.sill + o.height).min(height) })
}

/// Distance along the centre line of the point on it nearest to `p` (wall-local
/// plan mm).
pub fn project(path: &[P2], p: P2) -> Option<f64> {
    let (pts, closed) = centre_line(path);
    let st = stretches(&pts, closed, 0.0);
    st.iter()
        .map(|s| {
            let d = [s.to[0] - s.from[0], s.to[1] - s.from[1]];
            let l2 = (d[0] * d[0] + d[1] * d[1]).max(1e-12);
            let t = (((p[0] - s.from[0]) * d[0] + (p[1] - s.from[1]) * d[1]) / l2).clamp(0.0, 1.0);
            let q = [s.from[0] + d[0] * t, s.from[1] + d[1] * t];
            (dist(p, q), s.start + t * s.length)
        })
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, at)| at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn door(at: f64, width: f64) -> Opening {
        Opening { at, width, height: 2100.0, sill: 0.0, door: None }
    }

    #[test]
    fn openings_fit_on_one_stretch_clear_of_corners() {
        let path = [[0.0, 0.0], [5000.0, 0.0], [5000.0, 4000.0]];
        let r = place(
            &path,
            Top::new(3000.0, &[]),
            200.0,
            &[door(1000.0, 900.0), door(4900.0, 900.0), door(7000.0, 1000.0)],
        );
        let p = r[0].clone().unwrap();
        assert_eq!((p.stretch, p.a, p.b, p.top), (0, 550.0, 1450.0, 2100.0));
        assert!(r[1].is_err(), "runs into the corner");
        let p = r[2].clone().unwrap();
        assert_eq!((p.stretch, p.a, p.b), (1, 1500.0, 2500.0));
        let r = place(&path, Top::new(3000.0, &[]), 200.0, &[door(1000.0, 900.0), door(1500.0, 900.0)]);
        assert!(r[1].as_ref().unwrap_err().contains("overlaps opening 0"));
        assert_eq!(project(&path, [5100.0, 2000.0]), Some(7000.0));
    }

    #[test]
    fn a_sloped_top_limits_the_openings_below_it() {
        let path = [[0.0, 0.0], [10000.0, 0.0]];
        let points = [[0.0, 2000.0], [5000.0, 4000.0], [5000.0, 5000.0], [10000.0, 5000.0]];
        let top = Top::new(5000.0, &points);
        assert_eq!((top.before(2500.0), top.before(5000.0), top.after(5000.0)), (3000.0, 4000.0, 5000.0));
        assert_eq!((top.after(12000.0), top.lowest(4000.0, 6000.0)), (5000.0, 3600.0));
        let r = place(&path, top, 200.0, &[door(1000.0, 1000.0), door(4500.0, 1000.0), door(7000.0, 1000.0)]);
        assert_eq!(r[0].clone().unwrap().top, 2100.0);
        assert!(r[1].as_ref().unwrap_err().contains("step"));
        assert!(r[2].is_ok());
        let low = Opening { height: 3000.0, ..door(1000.0, 1000.0) };
        assert_eq!(place(&path, top, 200.0, &[low])[0].clone().unwrap().top, 2200.0);
        assert!(Top::check(&points).is_ok());
        assert!(Top::check(&[[0.0, 0.0]]).is_err());
        assert!(Top::check(&[[500.0, 1.0], [0.0, 1.0]]).is_err());
    }
}

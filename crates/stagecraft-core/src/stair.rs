//! The profile of a straight stair, seen from its side: treads and the line its
//! handrails and stringers follow. Shared by commands and geometry.

use crate::model::Landing;

/// One tread: from `y0` to `y1` along the stair, its top at `z`, mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tread {
    pub y0: f64,
    pub y1: f64,
    pub z: f64,
    pub landing: bool,
}

/// The treads from bottom to top. The last of the `steps` risers reaches the upper
/// floor, so there is one tread fewer than steps.
pub fn treads(rise: f64, steps: u32, going: f64, landings: &[Landing]) -> Vec<Tread> {
    let r = rise / f64::from(steps.max(1));
    let mut y = 0.0;
    (1..steps)
        .map(|k| {
            let landing = landings.iter().find(|l| l.after == k);
            let depth = landing.map_or(going, |l| l.depth);
            let t = Tread { y0: y, y1: y + depth, z: r * f64::from(k), landing: landing.is_some() };
            y += depth;
            t
        })
        .collect()
}

/// Usual depth of a tread, mm.
pub const GOING: f64 = 280.0;

/// The fewest steps that keep each at 175 mm or less.
pub fn default_steps(rise: f64) -> u32 {
    ((rise / 175.0).ceil() as u32).max(2)
}

/// Plan length from the first riser to the last, mm.
pub fn run(rise: f64, steps: u32, going: f64, landings: &[Landing]) -> f64 {
    treads(rise, steps, going, landings).last().map_or(0.0, |t| t.y1)
}

/// The nosing line as (y, z) corners: every flight has the same pitch, landings are
/// level.
pub fn nosing_line(rise: f64, steps: u32, going: f64, landings: &[Landing]) -> Vec<[f64; 2]> {
    let ts = treads(rise, steps, going, landings);
    let mut out = vec![[0.0, rise / f64::from(steps.max(1))]];
    for t in ts.iter().filter(|t| t.landing) {
        out.extend([[t.y0, t.z], [t.y1 - going, t.z]]);
    }
    out.push([ts.last().map_or(0.0, |t| t.y1), rise]);
    out.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6);
    out
}

/// Why these values make no stair, if so.
pub fn check(rise: f64, steps: u32, going: f64, landings: &[Landing]) -> Result<(), String> {
    if !(rise > 0.0 && rise.is_finite() && going > 0.0 && going.is_finite()) {
        return Err("rise and going must be positive numbers of mm".into());
    }
    if !(2..=500).contains(&steps) {
        return Err("a stair has 2 to 500 steps".into());
    }
    for (i, l) in landings.iter().enumerate() {
        if !(1..steps).contains(&l.after) {
            return Err(format!("a landing comes after step 1 to {}", steps - 1));
        }
        if !(l.depth >= going && l.depth.is_finite()) {
            return Err("a landing is at least as deep as a tread".into());
        }
        if landings[..i].iter().any(|m| m.after == l.after) {
            return Err(format!("two landings after step {}", l.after));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_landing_splits_the_stair_into_flights_of_one_pitch() {
        let l = [Landing { after: 3, depth: 1000.0 }];
        let ts = treads(1000.0, 5, 300.0, &l);
        assert_eq!(ts.len(), 4);
        assert_eq!((ts[2].y0, ts[2].y1, ts[2].z), (600.0, 1600.0, 600.0));
        assert_eq!(run(1000.0, 5, 300.0, &l), 1900.0);
        let n = nosing_line(1000.0, 5, 300.0, &l);
        assert_eq!(n, vec![[0.0, 200.0], [600.0, 600.0], [1300.0, 600.0], [1900.0, 1000.0]]);
        assert!(check(1000.0, 5, 300.0, &[Landing { after: 5, depth: 1000.0 }]).is_err());
        assert!(check(1000.0, 5, 300.0, &[Landing { after: 2, depth: 100.0 }]).is_err());
    }
}

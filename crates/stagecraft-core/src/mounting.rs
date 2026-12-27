//! How the base of a fixture is mounted, apart from where its head points
//! ([`crate::model::Aim`]) and from what DMX does to it.
//!
//! The placement's rotation holds it: a GDTF hangs from its origin, so upright means
//! turned over. The heading (turn about the vertical) is the direction of the base's
//! local x, which every mounting keeps.

use glam::{DAffine3, DVec3};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::P3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mounting {
    /// Base up, as a GDTF is drawn.
    Hanging,
    /// Base down, on a floor or stand.
    Standing,
    /// Base upright against its support, body reaching sideways.
    Sideways,
    /// Any other rotation.
    Free,
}

/// The mounting of a fixture with this world transform.
pub fn of(world: &DAffine3) -> Mounting {
    let up = (world.matrix3 * DVec3::Z).normalize_or_zero().z;
    let x = (world.matrix3 * DVec3::X).normalize_or_zero().z;
    if up > 1.0 - 1e-6 {
        Mounting::Hanging
    } else if up < -1.0 + 1e-6 {
        Mounting::Standing
    } else if up.abs() < 1e-4 && x.abs() < 1e-4 {
        Mounting::Sideways
    } else {
        Mounting::Free
    }
}

/// Turn about the vertical, degrees.
pub fn heading(world: &DAffine3) -> f64 {
    let flat = |v: DVec3| (v.x.hypot(v.y) > 1e-6).then(|| v.y.atan2(v.x).to_degrees());
    let x = flat(world.matrix3 * DVec3::X);
    // On end: x is vertical, y still tells the direction.
    let h = x.or_else(|| flat(world.matrix3 * DVec3::Y).map(|a| a - 90.0)).unwrap_or(0.0);
    let h = (h * 1e6).round() / 1e6;
    if h <= -180.0 { h + 360.0 } else { h + 0.0 }
}

/// World rotation of a mounting at a heading; `None` for [`Mounting::Free`].
pub fn rotation(m: Mounting, heading: f64) -> Option<P3> {
    let x = match m {
        Mounting::Hanging => 0.0,
        Mounting::Standing => 180.0,
        Mounting::Sideways => 90.0,
        Mounting::Free => return None,
    };
    Some([x, 0.0, heading])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::placement_to_affine;
    use crate::model::Placement;

    #[test]
    fn mountings_and_headings_read_back() {
        for m in [Mounting::Hanging, Mounting::Standing, Mounting::Sideways] {
            for h in [0.0, 30.0, -135.0, 180.0] {
                let w =
                    placement_to_affine(&Placement { position: [1.0, 2.0, 3.0], rotation: rotation(m, h).unwrap() });
                assert_eq!((of(&w), heading(&w)), (m, h));
            }
        }
        let w = placement_to_affine(&Placement { position: [0.0; 3], rotation: [30.0, 0.0, 45.0] });
        assert_eq!((of(&w), heading(&w)), (Mounting::Free, 45.0));
    }
}

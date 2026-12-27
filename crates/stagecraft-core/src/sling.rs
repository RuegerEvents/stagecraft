//! Round slings that hold a chain hoist on beams of the building: over the top, down
//! both sides and together on the hoist's upper hook.

use glam::{DVec2, DVec3};

use crate::command::CmdError;
use crate::geom;
use crate::model::{Document, Id, Object, ObjectKind, P3, Sling};

/// Beams this far beside a hoist's hook still count as above it, mm.
const REACH: f64 = 350.0;
/// Top of the hoist's body above its lower hook, mm; the upper hook stays over it.
pub const BODY_TOP: f64 = 220.0;

/// Where a vertical cut across a beam passes a point in plan.
struct Cut {
    id: Id,
    /// Unit vector across the beam in plan.
    across: DVec2,
    /// Along `across` from the point, and heights, world mm.
    side: [f64; 2],
    z: [f64; 2],
}

fn cut(doc: &Document, o: &Object, at: DVec3) -> Option<Cut> {
    let ObjectKind::Beam { length, width, height, .. } = o.kind else { return None };
    let w = geom::world(doc, o.id)?;
    let (start, dir) = (w.translation, w.transform_vector3(DVec3::X));
    let flat = dir.truncate();
    let run = flat.length();
    if run < 0.2 {
        return None; // a post
    }
    let along = (at.truncate() - start.truncate()).dot(flat) / (run * run);
    if !(0.0..=length).contains(&along) {
        return None;
    }
    let axis = start + dir * along;
    let across = DVec2::new(-flat.y, flat.x) / run;
    let mid = (axis.truncate() - at.truncate()).dot(across);
    // A pitched beam is taller in a vertical cut.
    let half = height / 2.0 / run;
    Some(Cut { id: o.id, across, side: [mid - width / 2.0, mid + width / 2.0], z: [axis.z - half, axis.z + half] })
}

/// The sling of `hoist` around `beams`, or around those next above it when none are
/// given. `drop` is the height from the beams' underside to the upper hook.
pub fn fit(
    doc: &Document,
    hoist: Id,
    beams: &[Id],
    drop: Option<f64>,
    color: &str,
) -> Result<(Sling, Vec<Id>), CmdError> {
    let world = geom::world(doc, hoist).ok_or_else(|| CmdError::not_found("object", hoist))?;
    let at = world.translation;
    let mut cuts: Vec<Cut> = Vec::new();
    if beams.is_empty() {
        let over = |c: &Cut| c.z[0] > at.z + BODY_TOP && c.side[0] < REACH && c.side[1] > -REACH;
        cuts.extend(doc.objects.values().filter_map(|o| cut(doc, o, at)).filter(over));
        cuts.sort_by(|a, b| a.z[0].total_cmp(&b.z[0]));
        // The lowest, and a twin beside it.
        if let Some(low) = cuts.first().map(|c| (c.z[0], c.across)) {
            cuts.retain(|c| c.z[0] - low.0 < 60.0 && c.across.perp_dot(low.1).abs() < 0.05);
        }
    } else {
        for id in beams {
            let o = doc.objects.get(id).ok_or_else(|| CmdError::not_found("object", id))?;
            cuts.push(
                cut(doc, o, at).ok_or_else(|| CmdError::invalid(format!("{} does not pass over the hoist", o.name)))?,
            );
        }
    }
    let Some(across) = cuts.first().map(|c| c.across) else {
        return Err(CmdError::invalid("no beam above the hoist to put a sling around"));
    };
    let (mut side, mut z) = ([f64::INFINITY, f64::NEG_INFINITY], [f64::INFINITY, f64::NEG_INFINITY]);
    for c in &cuts {
        // A twin drawn the other way round.
        let s = if c.across.dot(across) < 0.0 { [-c.side[1], -c.side[0]] } else { c.side };
        side = [side[0].min(s[0]), side[1].max(s[1])];
        z = [z[0].min(c.z[0]), z[1].max(c.z[1])];
    }
    let drop = drop.unwrap_or_else(|| (side[1] - side[0]).max(300.0));
    let hook = (z[0] - drop).max(at.z + BODY_TOP + 30.0);
    if hook >= z[0] {
        return Err(CmdError::invalid("the hoist hangs too close under the beam for a sling"));
    }
    // World to the hoist's own frame.
    let inv = world.inverse();
    let local = |s: f64, z: f64| -> P3 {
        inv.transform_point3((at.truncate() + across * s).extend(z)).to_array().map(|v| (v * 1e3).round() / 1e3)
    };
    let sling = Sling {
        hook: local(0.0, hook)[2],
        around: [local(side[0], z[0]), local(side[0], z[1]), local(side[1], z[1]), local(side[1], z[0])],
        color: color.to_owned(),
    };
    Ok((sling, cuts.iter().map(|c| c.id).collect()))
}

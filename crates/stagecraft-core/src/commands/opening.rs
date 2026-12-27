//! Doors, passages and windows in walls (`Opening`s kept in the wall itself).

use glam::DVec3;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::create::kind_mut;
use super::object;
use crate::command::{CmdError, CmdResult, Kind, Registry};
use crate::engine::Ctx;
use crate::geom::world;
use crate::model::{Document, Door, Id, ObjectKind, Opening, P2};
use crate::wall;

pub(super) fn register(r: &mut Registry) {
    r.add(
        "wall.add_opening",
        Kind::Edit,
        "Cut a door (single or double, hinge side, swing side), a passage or a window into a wall",
        add,
    );
    r.add("wall.update_opening", Kind::Edit, "Change position, size, sill or door of a wall opening", update);
    r.add("wall.remove_opening", Kind::Edit, "Remove an opening from a wall", remove);
}

/// A wall's path and openings, and which of them fit.
type Openings = (Vec<P2>, Vec<Opening>, Vec<bool>);

fn openings_of(doc: &Document, id: Id) -> Result<Openings, CmdError> {
    let kind = &object(doc, id)?.kind;
    match kind {
        ObjectKind::Wall { path, openings, .. } => {
            let fits = placed(kind, openings).iter().map(Result::is_ok).collect();
            Ok((path.clone(), openings.clone(), fits))
        }
        _ => Err(CmdError::invalid(format!("{id} is not a wall"))),
    }
}

/// Where `openings` would lie in the wall `kind`.
fn placed(kind: &ObjectKind, openings: &[Opening]) -> Vec<Result<wall::Placed, String>> {
    let ObjectKind::Wall { path, height, thickness, top, .. } = kind else { return Vec::new() };
    wall::place(path, wall::Top::new(*height, top), *thickness, openings)
}

/// `at`, or the distance along the wall nearest to the world plan point `near`.
fn position(doc: &Document, id: Id, path: &[P2], at: Option<f64>, near: Option<P2>) -> Result<Option<f64>, CmdError> {
    match (at, near) {
        (Some(_), Some(_)) => Err(CmdError::invalid_args("give `at` or `near`, not both")),
        (Some(a), None) => Ok(Some(a)),
        (None, Some(p)) => {
            let w = world(doc, id).expect("exists");
            let l = w.inverse().transform_point3(DVec3::new(p[0], p[1], w.translation.z));
            Ok(wall::project(path, [l.x, l.y]))
        }
        (None, None) => Ok(None),
    }
}

/// Store the openings if every one that fitted before (and the changed one) fits.
fn store(ctx: &mut Ctx, id: Id, openings: Vec<Opening>, changed: usize, before: &[bool]) -> CmdResult {
    let fits = placed(&object(ctx.doc(), id)?.kind, &openings);
    if let Err(e) = &fits[changed] {
        return Err(CmdError::invalid(format!("opening {changed}: {e}")));
    }
    for (i, f) in fits.iter().enumerate() {
        if let Err(e) = f
            && before.get(i).copied().unwrap_or(false)
        {
            return Err(CmdError::invalid(format!("opening {i} would no longer fit: {e}")));
        }
    }
    let p = fits[changed].clone().expect("checked");
    let o = openings[changed].clone();
    let ObjectKind::Wall { openings: slot, .. } = &mut kind_mut(ctx, id, "wall")?.kind else { unreachable!() };
    *slot = openings;
    Ok(json!({ "index": changed, "opening": o, "span": [o.span().0, o.span().1], "stretch": p.stretch }))
}

#[derive(Deserialize, JsonSchema)]
struct AddArgs {
    /// The wall.
    id: Id,
    /// Centre of the opening along the wall's centre line, mm from its first point
    /// (corners included). Give this or `near`.
    at: Option<f64>,
    /// A world plan point, mm: the opening is centred where the wall's centre line is
    /// nearest to it.
    near: Option<P2>,
    /// Clear width, mm. Default 1000.
    #[serde(default = "default_width")]
    width: f64,
    /// Clear height above the sill, mm. Default 2100.
    #[serde(default = "default_height")]
    height: f64,
    /// Bottom of the opening above the wall's base, mm. Default 0 (door, passage);
    /// above 0 for a window.
    #[serde(default)]
    sill: f64,
    /// Door leaves; leave out for a passage or a window. Example: a double door opening
    /// to the left of the wall's direction `{"leaves": 2, "swing": "left"}`.
    door: Option<Door>,
}

fn default_width() -> f64 {
    1000.0
}

fn default_height() -> f64 {
    2100.0
}

fn add(ctx: &mut Ctx, a: AddArgs) -> CmdResult {
    let (path, mut openings, before) = openings_of(ctx.doc(), a.id)?;
    let at = position(ctx.doc(), a.id, &path, a.at, a.near)?
        .ok_or_else(|| CmdError::invalid_args("give `at` (mm along the wall) or `near` (a plan point)"))?;
    openings.push(Opening { at, width: a.width, height: a.height, sill: a.sill, door: a.door });
    let i = openings.len() - 1;
    store(ctx, a.id, openings, i, &before)
}

#[derive(Deserialize, JsonSchema)]
struct UpdateArgs {
    /// The wall.
    id: Id,
    /// Which opening: its index in the wall's `openings` (from `object.get`).
    index: usize,
    /// New centre along the centre line, mm.
    at: Option<f64>,
    /// New centre nearest to this world plan point, mm.
    near: Option<P2>,
    /// Clear width, mm.
    width: Option<f64>,
    /// Clear height above the sill, mm.
    height: Option<f64>,
    /// Sill above the wall's base, mm.
    sill: Option<f64>,
    /// Door leaves (replaces the door).
    door: Option<Door>,
    /// Take the door out: a passage remains.
    #[serde(default)]
    no_door: bool,
}

fn update(ctx: &mut Ctx, a: UpdateArgs) -> CmdResult {
    let (path, mut openings, before) = openings_of(ctx.doc(), a.id)?;
    let at = position(ctx.doc(), a.id, &path, a.at, a.near)?;
    let o = openings
        .get_mut(a.index)
        .ok_or_else(|| CmdError::not_found("opening", format!("{} in wall {}", a.index, a.id)))?;
    if let Some(v) = at {
        o.at = v;
    }
    if let Some(v) = a.width {
        o.width = v;
    }
    if let Some(v) = a.height {
        o.height = v;
    }
    if let Some(v) = a.sill {
        o.sill = v;
    }
    if a.door.is_some() {
        o.door = a.door;
    }
    if a.no_door {
        o.door = None;
    }
    store(ctx, a.id, openings, a.index, &before)
}

#[derive(Deserialize, JsonSchema)]
struct RemoveArgs {
    /// The wall.
    id: Id,
    /// Index in the wall's `openings`; later openings move down by one.
    index: usize,
}

fn remove(ctx: &mut Ctx, a: RemoveArgs) -> CmdResult {
    let (_, mut openings, _) = openings_of(ctx.doc(), a.id)?;
    if a.index >= openings.len() {
        return Err(CmdError::not_found("opening", format!("{} in wall {}", a.index, a.id)));
    }
    let gone = openings.remove(a.index);
    let ObjectKind::Wall { openings: slot, .. } = &mut kind_mut(ctx, a.id, "wall")?.kind else { unreachable!() };
    *slot = openings;
    Ok(json!({ "removed": gone, "openings": slot.len() }))
}

/// Openings of a wall that no longer fit (after its path or size changed), for
/// command results.
pub(super) fn not_fitting(kind: &ObjectKind) -> Value {
    match kind {
        ObjectKind::Wall { openings, .. } => {
            let bad: Vec<Value> = placed(kind, openings)
                .into_iter()
                .enumerate()
                .filter_map(|(i, r)| r.err().map(|e| json!({ "index": i, "problem": e })))
                .collect();
            json!(bad)
        }
        _ => json!([]),
    }
}

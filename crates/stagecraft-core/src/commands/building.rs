//! Parts of the building: beams things hang on, stairs, railings, and the dormers of
//! sloped ceilings. Walls and floors are in `create`, ceilings in `stage`.

use glam::DVec3;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::create::{Common, insert, kind_mut, line_placement, positive};
use super::object;
use super::stage::{non_negative, opt_positive, set};
use crate::command::{CmdError, CmdResult, Kind, Registry};
use crate::engine::Ctx;
use crate::geom::world;
use crate::model::{Document, Dormer, Id, Infill, Landing, ObjectKind, P2, P3, Placement};
use crate::{roof, stair};

pub(super) fn register(r: &mut Registry) {
    r.add("beam.create", Kind::Edit, "Create a building beam (joist, rafter, girder) that fixtures can hang on", beam);
    r.add("beam.update", Kind::Edit, "Change length, cross-section, hanging line or load limit of a beam", beam_update);
    r.add("stair.create", Kind::Edit, "Create a straight stair with optional landings and handrails", stairs);
    r.add("stair.update", Kind::Edit, "Change width, rise, steps, landings or handrails of a stair", stair_update);
    r.add("railing.create", Kind::Edit, "Create a railing (balustrade, gallery parapet) along a polyline", railing);
    r.add("railing.update", Kind::Edit, "Change path, height or infill of a railing", railing_update);
    r.add("ceiling.add_dormer", Kind::Edit, "Build a gabled dormer into an edge of a ceiling or roof", dormer_add);
    r.add("ceiling.update_dormer", Kind::Edit, "Change position or size of a dormer", dormer_update);
    r.add("ceiling.remove_dormer", Kind::Edit, "Remove a dormer; the roof closes again", dormer_remove);
}

// ---------------------------------------------------------------- beams

#[derive(Deserialize, JsonSchema)]
struct BeamArgs {
    #[serde(flatten)]
    common: Common,
    /// Start of the beam's axis, mm, relative to the parent or layer.
    start: P3,
    /// End of the axis, mm. Beams may be sloped.
    end: P3,
    /// Horizontal size of the cross-section, mm. Default 200.
    #[serde(default = "d200")]
    width: f64,
    /// Vertical size of the cross-section, mm. Default 300.
    #[serde(default = "d300")]
    height: f64,
    /// Where clamps sit in the cross-section, `[across, up]` in mm from the axis.
    /// Default: the middle of the underside. A bracket on the side of the beam is e.g.
    /// `[250, 0]`; positive is to the left, looking from start to end.
    hang: Option<P2>,
    /// Allowed payload, kg, if known. Load reports flag what goes over it.
    max_load: Option<f64>,
}

fn d200() -> f64 {
    200.0
}
fn d300() -> f64 {
    300.0
}

fn beam(ctx: &mut Ctx, a: BeamArgs) -> CmdResult {
    positive("width", a.width)?;
    positive("height", a.height)?;
    opt_positive(&[("max_load", a.max_load)])?;
    let (p, length) = line_placement(a.start, a.end);
    if length < 1.0 {
        return Err(CmdError::invalid_args("beam start and end are the same point"));
    }
    let kind = ObjectKind::Beam { length, width: a.width, height: a.height, hang: a.hang, max_load: a.max_load };
    insert(ctx, a.common, "Beam", p, kind)
}

#[derive(Deserialize, JsonSchema)]
struct BeamUpdateArgs {
    id: Id,
    /// mm, along the beam from its start.
    length: Option<f64>,
    /// Horizontal size of the cross-section, mm.
    width: Option<f64>,
    /// Vertical size of the cross-section, mm.
    height: Option<f64>,
    /// Where clamps sit, `[across, up]` in mm from the axis. What hangs on the beam
    /// moves along.
    hang: Option<P2>,
    /// Clamps sit in the middle of the underside again.
    #[serde(default)]
    hang_below: bool,
    /// Allowed payload, kg; 0 = unknown.
    max_load: Option<f64>,
}

fn beam_update(ctx: &mut Ctx, a: BeamUpdateArgs) -> CmdResult {
    opt_positive(&[("length", a.length), ("width", a.width), ("height", a.height)])?;
    if let Some(v) = a.max_load {
        non_negative("max_load", v)?;
    }
    let o = kind_mut(ctx, a.id, "beam")?;
    let ObjectKind::Beam { length, width, height, hang, max_load } = &mut o.kind else { unreachable!() };
    set(length, a.length);
    set(width, a.width);
    set(height, a.height);
    if a.hang.is_some() || a.hang_below {
        *hang = a.hang.filter(|_| !a.hang_below);
    }
    if let Some(v) = a.max_load {
        *max_load = (v > 0.0).then_some(v);
    }
    let result = json!(o.kind);
    crate::mounts::refresh(ctx.doc_mut(), a.id);
    Ok(result)
}

// ---------------------------------------------------------------- stairs

#[derive(Deserialize, JsonSchema)]
struct StairArgs {
    #[serde(flatten)]
    common: Common,
    /// Middle of the first riser on the lower floor, mm, relative to the parent or layer.
    #[serde(default)]
    position: P3,
    /// Degrees about z. Default 0: the stair climbs towards +y (upstage).
    #[serde(default)]
    rotation: f64,
    /// Width across, mm. Default 1200.
    #[serde(default = "d1200")]
    width: f64,
    /// Height from floor to floor, mm.
    rise: f64,
    /// Number of steps (risers); the last one reaches the upper floor. Default: as many
    /// as keep a step at 175 mm or less.
    steps: Option<u32>,
    /// Depth of a tread, mm. Default 280.
    #[serde(default = "d280")]
    going: f64,
    /// Landings: treads that are deeper, e.g. `[{"after": 10, "depth": 1000}]`.
    #[serde(default)]
    landings: Vec<Landing>,
    /// Handrail on the left, seen climbing. Default true.
    #[serde(default = "yes")]
    rail_left: bool,
    /// Handrail on the right, seen climbing. Default true.
    #[serde(default = "yes")]
    rail_right: bool,
    /// Solid down to the floor instead of open treads on stringers. Default false.
    #[serde(default)]
    solid: bool,
}

fn d1200() -> f64 {
    1200.0
}
fn d280() -> f64 {
    stair::GOING
}
fn yes() -> bool {
    true
}

/// The result of a stair edit: its parameters and what follows from them.
fn stair_info(kind: &ObjectKind) -> Value {
    let ObjectKind::Stair { rise, steps, going, landings, .. } = kind else { return json!(null) };
    json!({ "step_rise": rise / f64::from(*steps), "run": stair::run(*rise, *steps, *going, landings) })
}

fn stairs(ctx: &mut Ctx, a: StairArgs) -> CmdResult {
    positive("width", a.width)?;
    positive("rise", a.rise)?;
    let steps = a.steps.unwrap_or_else(|| stair::default_steps(a.rise));
    stair::check(a.rise, steps, a.going, &a.landings).map_err(CmdError::invalid_args)?;
    let kind = ObjectKind::Stair {
        width: a.width,
        rise: a.rise,
        steps,
        going: a.going,
        landings: a.landings,
        rail_left: a.rail_left,
        rail_right: a.rail_right,
        solid: a.solid,
    };
    let info = stair_info(&kind);
    let p = Placement { position: a.position, rotation: [0.0, 0.0, a.rotation] };
    let mut out = insert(ctx, a.common, "Stair", p, kind)?;
    out["steps"] = json!(steps);
    out["step_rise"] = info["step_rise"].clone();
    out["run"] = info["run"].clone();
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
struct StairUpdateArgs {
    id: Id,
    /// Width across, mm.
    width: Option<f64>,
    /// Height from floor to floor, mm.
    rise: Option<f64>,
    /// Number of steps (risers).
    steps: Option<u32>,
    /// Depth of a tread, mm.
    going: Option<f64>,
    /// Replaces all landings.
    landings: Option<Vec<Landing>>,
    /// Handrail on the left, seen climbing.
    rail_left: Option<bool>,
    /// Handrail on the right, seen climbing.
    rail_right: Option<bool>,
    /// Solid down to the floor.
    solid: Option<bool>,
}

fn stair_update(ctx: &mut Ctx, a: StairUpdateArgs) -> CmdResult {
    opt_positive(&[("width", a.width)])?;
    let o = kind_mut(ctx, a.id, "stair")?;
    let ObjectKind::Stair { width, rise, steps, going, landings, rail_left, rail_right, solid } = &mut o.kind else {
        unreachable!()
    };
    set(width, a.width);
    set(rise, a.rise);
    set(steps, a.steps);
    set(going, a.going);
    set(landings, a.landings);
    set(rail_left, a.rail_left);
    set(rail_right, a.rail_right);
    set(solid, a.solid);
    // A failed command is rolled back, so checking the result is enough.
    stair::check(*rise, *steps, *going, landings).map_err(CmdError::invalid_args)?;
    let mut out = json!(o.kind);
    let info = stair_info(&o.kind);
    out["step_rise"] = info["step_rise"].clone();
    out["run"] = info["run"].clone();
    Ok(out)
}

// ---------------------------------------------------------------- railings

#[derive(Deserialize, JsonSchema)]
struct RailingArgs {
    #[serde(flatten)]
    common: Common,
    /// Centre line in plan, mm, at least 2 points; repeat the first point to close it.
    path: Vec<P2>,
    /// Top of the handrail above the base, mm. Default 1000.
    #[serde(default = "d1000")]
    height: f64,
    /// What fills it between the posts. Default balusters.
    #[serde(default)]
    infill: Infill,
    /// Base height above the layer, mm. Default 0.
    #[serde(default)]
    z: f64,
}

fn d1000() -> f64 {
    1000.0
}

fn check_path(p: &[P2]) -> Result<(), CmdError> {
    if crate::wall::centre_line(p).0.len() < 2 {
        return Err(CmdError::invalid_args("a railing path needs at least 2 different points"));
    }
    Ok(())
}

fn railing(ctx: &mut Ctx, a: RailingArgs) -> CmdResult {
    check_path(&a.path)?;
    positive("height", a.height)?;
    let p = Placement { position: [0.0, 0.0, a.z], ..Default::default() };
    insert(ctx, a.common, "Railing", p, ObjectKind::Railing { path: a.path, height: a.height, infill: a.infill })
}

#[derive(Deserialize, JsonSchema)]
struct RailingUpdateArgs {
    id: Id,
    /// Centre line, mm, relative to the railing's placement.
    path: Option<Vec<P2>>,
    /// Top of the handrail above the base, mm.
    height: Option<f64>,
    /// What fills it between the posts.
    infill: Option<Infill>,
}

fn railing_update(ctx: &mut Ctx, a: RailingUpdateArgs) -> CmdResult {
    if let Some(p) = &a.path {
        check_path(p)?;
    }
    opt_positive(&[("height", a.height)])?;
    let o = kind_mut(ctx, a.id, "railing")?;
    let ObjectKind::Railing { path, height, infill } = &mut o.kind else { unreachable!() };
    set(path, a.path);
    set(height, a.height);
    set(infill, a.infill);
    Ok(json!(o.kind))
}

// ---------------------------------------------------------------- dormers

fn dormers_of(doc: &Document, id: Id) -> Result<(Vec<P2>, Vec<Dormer>), CmdError> {
    match &object(doc, id)?.kind {
        ObjectKind::Ceiling { outline, dormers, .. } => Ok((outline.clone(), dormers.clone())),
        _ => Err(CmdError::invalid(format!("{id} is not a ceiling"))),
    }
}

/// `at`, or the distance along the outline nearest to the world plan point `near`.
fn along(doc: &Document, id: Id, outline: &[P2], at: Option<f64>, near: Option<P2>) -> Result<Option<f64>, CmdError> {
    match (at, near) {
        (Some(_), Some(_)) => Err(CmdError::invalid_args("give `at` or `near`, not both")),
        (Some(a), None) => Ok(Some(a)),
        (None, Some(p)) => {
            let w = world(doc, id).expect("exists");
            let l = w.inverse().transform_point3(DVec3::new(p[0], p[1], w.translation.z));
            Ok(roof::project(outline, [l.x, l.y]))
        }
        (None, None) => Ok(None),
    }
}

/// Store the dormers if the changed one fits and none that fitted before is lost.
fn store(ctx: &mut Ctx, id: Id, dormers: Vec<Dormer>, changed: usize) -> CmdResult {
    let (outline, before) = dormers_of(ctx.doc(), id)?;
    let before: Vec<bool> = roof::place(&outline, &before).iter().map(Result::is_ok).collect();
    let fits = roof::place(&outline, &dormers);
    if let Err(e) = &fits[changed] {
        return Err(CmdError::invalid(format!("dormer {changed}: {e}")));
    }
    for (i, f) in fits.iter().enumerate() {
        if let Err(e) = f
            && before.get(i).copied().unwrap_or(false)
        {
            return Err(CmdError::invalid(format!("dormer {i} would no longer fit: {e}")));
        }
    }
    let d = dormers[changed];
    let ObjectKind::Ceiling { dormers: slot, .. } = &mut kind_mut(ctx, id, "ceiling")?.kind else { unreachable!() };
    *slot = dormers;
    Ok(json!({ "index": changed, "dormer": d }))
}

#[derive(Deserialize, JsonSchema)]
struct DormerAddArgs {
    /// The ceiling.
    id: Id,
    /// Middle of the dormer's base along the ceiling's outline, mm from its first point.
    /// Give this or `near`.
    at: Option<f64>,
    /// A world plan point, mm: the base is centred where the outline is nearest to it.
    near: Option<P2>,
    /// Width of the base along the edge, mm. Default 2000.
    #[serde(default = "d2000")]
    width: f64,
    /// How far the ridge runs into the roof in plan, mm. Default 2000.
    #[serde(default = "d2000")]
    depth: f64,
    /// Peak of the gable above the roof's underside at the edge, mm. Default 1500.
    #[serde(default = "d1500")]
    height: f64,
}

fn d1500() -> f64 {
    1500.0
}
fn d2000() -> f64 {
    2000.0
}

fn dormer_add(ctx: &mut Ctx, a: DormerAddArgs) -> CmdResult {
    let (outline, mut dormers) = dormers_of(ctx.doc(), a.id)?;
    let at = along(ctx.doc(), a.id, &outline, a.at, a.near)?
        .ok_or_else(|| CmdError::invalid_args("give `at` (mm along the outline) or `near` (a plan point)"))?;
    dormers.push(Dormer { at, width: a.width, depth: a.depth, height: a.height });
    let i = dormers.len() - 1;
    store(ctx, a.id, dormers, i)
}

#[derive(Deserialize, JsonSchema)]
struct DormerUpdateArgs {
    /// The ceiling.
    id: Id,
    /// Which dormer: its index in the ceiling's `dormers` (from `object.get`).
    index: usize,
    /// New middle of the base along the outline, mm.
    at: Option<f64>,
    /// New middle nearest to this world plan point, mm.
    near: Option<P2>,
    /// Width of the base, mm.
    width: Option<f64>,
    /// How far the ridge runs into the roof in plan, mm.
    depth: Option<f64>,
    /// Peak of the gable above the roof's underside at the edge, mm.
    height: Option<f64>,
}

fn missing(index: usize, id: Id) -> CmdError {
    CmdError::not_found("dormer", format!("{index} in ceiling {id}"))
}

fn dormer_update(ctx: &mut Ctx, a: DormerUpdateArgs) -> CmdResult {
    let (outline, mut dormers) = dormers_of(ctx.doc(), a.id)?;
    let at = along(ctx.doc(), a.id, &outline, a.at, a.near)?;
    let d = dormers.get_mut(a.index).ok_or_else(|| missing(a.index, a.id))?;
    set(&mut d.at, at);
    set(&mut d.width, a.width);
    set(&mut d.depth, a.depth);
    set(&mut d.height, a.height);
    store(ctx, a.id, dormers, a.index)
}

#[derive(Deserialize, JsonSchema)]
struct DormerRemoveArgs {
    /// The ceiling.
    id: Id,
    /// Index in the ceiling's `dormers`; later dormers move down by one.
    index: usize,
}

fn dormer_remove(ctx: &mut Ctx, a: DormerRemoveArgs) -> CmdResult {
    let (_, dormers) = dormers_of(ctx.doc(), a.id)?;
    if a.index >= dormers.len() {
        return Err(missing(a.index, a.id));
    }
    let ObjectKind::Ceiling { dormers, .. } = &mut kind_mut(ctx, a.id, "ceiling")?.kind else { unreachable!() };
    let gone = dormers.remove(a.index);
    Ok(json!({ "removed": gone, "dormers": dormers.len() }))
}

/// Dormers of a ceiling that no longer fit (after its outline changed), for command
/// results.
pub(super) fn not_fitting(kind: &ObjectKind) -> Vec<Value> {
    let ObjectKind::Ceiling { outline, dormers, .. } = kind else { return Vec::new() };
    roof::place(outline, dormers)
        .into_iter()
        .enumerate()
        .filter_map(|(i, r)| r.err().map(|e| json!({ "index": i, "problem": e })))
        .collect()
}

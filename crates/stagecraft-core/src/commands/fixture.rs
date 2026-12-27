//! Fixtures, the GDTF library, plan symbols and the DMX patch.

use std::collections::BTreeSet;
use std::collections::hash_map::Entry;
use std::path::PathBuf;

use glam::DVec3;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::create::{Common, insert};
use super::{ensure_exists, object};
use crate::command::{CmdError, CmdResult, Kind, Registry};
use crate::engine::Ctx;
use crate::fixture_type::{self, FixtureType, SYMBOLS};
use crate::model::{Aim, Document, Id, ObjectKind, P3, Placement, format_address, parse_address};
use crate::mounting::{self, Mounting};
use crate::patch;
use stagecraft_gdtf::{Gdtf, Lod, Reach};

pub(super) fn register(r: &mut Registry) {
    r.add(
        "fixture.create",
        Kind::Edit,
        "Create a fixture of a GDTF type and mode, optionally hung on a parent",
        create,
    );
    r.add(
        "fixture.update",
        Kind::Edit,
        "Change FID, CID, type, mode, address(es), weight, pan or tilt of one fixture",
        update,
    );
    r.add(
        "fixture.aim",
        Kind::Edit,
        "Turn fixtures so their beams hit a point; reports pan and tilt (set them directly with fixture.update)",
        aim_at,
    );
    r.add(
        "fixture.orient",
        Kind::Edit,
        "Mount fixtures hanging, standing, sideways or at any angle; a turned head keeps lighting the same point",
        orient,
    );
    r.add("fixture.number", Kind::Edit, "Give fixtures consecutive FIDs in the given order", number);
    r.add(
        "fixture.set_type",
        Kind::Edit,
        "Swap the GDTF type (and mode) of fixtures, keeping FID, address and position",
        set_type,
    );
    r.add("gdtf.import", Kind::Edit, "Import a .gdtf file into the document's fixture type library", import);
    r.add(
        "gdtf.create",
        Kind::Edit,
        "Create a placeholder fixture type (a generated GDTF: box body, weight, power, DMX modes) for a fixture without a GDTF",
        create_placeholder,
    );
    r.add(
        "gdtf.library",
        Kind::Query,
        "List the fixture types in the document: modes, footprints, weight, symbol",
        library,
    );
    r.add(
        "gdtf.update",
        Kind::Edit,
        "Set a fixture type's connected load (W) or mark it as running on a battery",
        update_type,
    );
    r.add(
        "power.report",
        Kind::Query,
        "Connected load of fixtures: per fixture, in total and per circuit; battery fixtures apart",
        power_report,
    );
    r.add("gdtf.remove", Kind::Edit, "Remove a fixture type from the library (refuses while fixtures use it)", remove);
    r.add("symbol.assign", Kind::Edit, "Assign a built-in plan symbol to a fixture type, or clear it", assign_symbol);
    r.add("symbol.list", Kind::Query, "The built-in plan symbols", list_symbols);
    r.add("patch.auto", Kind::Edit, "Patch fixtures one after another from a start address, skipping used slots", auto);
    r.add(
        "patch.check",
        Kind::Query,
        "Patch problems: overlapping addresses, universe overruns, unpatched fixtures",
        check,
    );
}

#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
pub(super) enum AddressArg {
    Absolute(u32),
    Text(String),
}

impl AddressArg {
    fn resolve(&self) -> Result<u32, CmdError> {
        let n = match self {
            AddressArg::Absolute(n) => (*n >= 1).then_some(*n),
            AddressArg::Text(s) => parse_address(s),
        };
        n.ok_or_else(|| CmdError::invalid_args("address must be like 1.001 or an absolute number ≥ 1"))
    }

    /// `None` for "unpatch" (0 or empty text).
    fn resolve_or_clear(&self) -> Result<Option<u32>, CmdError> {
        match self {
            AddressArg::Absolute(0) => Ok(None),
            AddressArg::Text(s) if s.trim().is_empty() => Ok(None),
            x => x.resolve().map(Some),
        }
    }
}

fn check_fid(doc: &Document, fid: u32, except: Option<Id>) -> Result<(), CmdError> {
    let taken = doc
        .objects
        .values()
        .find(|o| Some(o.id) != except && matches!(o.kind, ObjectKind::Fixture { fid: Some(f), .. } if f == fid));
    match taken {
        Some(o) => Err(CmdError::invalid(format!("FID {fid} is already used by {} ({})", o.name, o.id))),
        None => Ok(()),
    }
}

fn library_type<'d>(doc: &'d Document, key: &str) -> Result<&'d FixtureType, CmdError> {
    doc.fixture_types.get(key).ok_or_else(|| {
        let known: Vec<&str> = doc.fixture_types.keys().map(String::as_str).collect();
        CmdError::not_found(
            "fixture type",
            format!("{key} (import it with gdtf.import; the library has: {})", known.join(", ")),
        )
    })
}

/// The mode to use: `want` (must exist), else `keep` if the type has it, else the
/// first mode.
fn pick_mode(t: &FixtureType, want: Option<&str>, keep: Option<&str>) -> Result<Option<String>, CmdError> {
    if let Some(w) = want {
        return match t.mode(w) {
            Some(m) => Ok(Some(m.name.clone())),
            None => Err(CmdError::invalid_args(format!(
                "{} has no mode `{w}`; modes: {}",
                t.key,
                t.modes.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ")
            ))),
        };
    }
    Ok(keep.and_then(|k| t.mode(k)).or(t.modes.first()).map(|m| m.name.clone()))
}

#[derive(Deserialize, JsonSchema)]
struct CreateArgs {
    /// Mechanical beam angle in degrees, within the type's manual zoom range.
    manual_zoom_deg: Option<f64>,
    /// Turn of the yoke about the vertical, degrees. 0 is the GDTF's own pose.
    pan_deg: Option<f64>,
    /// Tilt of the head, degrees: 0 = beam straight down, negative towards the
    /// fixture's local -y, positive towards +y.
    tilt_deg: Option<f64>,
    #[serde(flatten)]
    common: Common,
    /// mm, relative to the parent or layer. The origin is the hanging point; the
    /// GDTF body hangs below it. Omit to use the host mounting height.
    position: Option<P3>,
    /// Degrees about x, y, z (Rz · Ry · Rx). A fixture standing on the floor is
    /// turned over: `[180, 0, 0]`.
    #[serde(default)]
    rotation: P3,
    /// Fixture ID, unique in the document.
    fid: Option<u32>,
    /// Custom ID (MVR CustomId).
    cid: Option<String>,
    /// DMX address of the first break: `1.001`, `2.17` or an absolute number.
    address: Option<AddressArg>,
    /// Addresses of further DMX breaks (multi-break modes), in break order.
    #[serde(default)]
    extra_addresses: Vec<AddressArg>,
    /// Fixture type key from `gdtf.library` (`Manufacturer@Name`).
    #[serde(alias = "gdtf_type", alias = "type")]
    #[schemars(extend("x-aliases" = ["gdtf_type", "type"]))]
    gdtf: Option<String>,
    /// DMX mode of the type. Default: its first mode.
    mode: Option<String>,
    /// Weight in kg, for load sums. Default: the GDTF's weight.
    weight_kg: Option<f64>,
    /// Connected load in W for this fixture. Default: the type's (`gdtf.update`).
    power_w: Option<f64>,
    /// Runs on a battery (no mains connection, no connected load). Default: as the
    /// type says.
    battery: Option<bool>,
}

/// `now` with the given angles replaced.
fn turned(now: Aim, pan: Option<f64>, tilt: Option<f64>) -> Result<Aim, CmdError> {
    let aim = Aim { pan: pan.unwrap_or(now.pan), tilt: tilt.unwrap_or(now.tilt) };
    if !(aim.pan.abs() <= 720.0 && aim.tilt.abs() <= 360.0) {
        return Err(CmdError::invalid_args("pan_deg must be within ±720 and tilt_deg within ±360 degrees"));
    }
    Ok(aim)
}

fn check_zoom(doc: &Document, key: Option<&str>, angle: Option<f64>) -> Result<(), CmdError> {
    if let Some(value) = angle {
        let range = key
            .and_then(|k| doc.fixture_types.get(k))
            .and_then(|t| t.zoom_range())
            .ok_or_else(|| CmdError::invalid_args("This fixture type has no manual zoom range"))?;
        if stagecraft_mvr::optics::ManualZoom::new(value, range).is_none() {
            return Err(CmdError::invalid_args(format!(
                "manual_zoom_deg must be between {} and {} degrees",
                range[0], range[1]
            )));
        }
    }
    Ok(())
}

fn create(ctx: &mut Ctx, a: CreateArgs) -> CmdResult {
    let doc = ctx.doc();
    if let Some(f) = a.fid {
        check_fid(doc, f, None)?;
    }
    let address = a.address.as_ref().map(AddressArg::resolve).transpose()?;
    let extra =
        a.extra_addresses.iter().map(|x| x.resolve_or_clear().map(|v| v.unwrap_or(0))).collect::<Result<_, _>>()?;
    if a.weight_kg.is_some_and(|w| !(w >= 0.0 && w.is_finite())) {
        return Err(CmdError::invalid_args("weight_kg must be zero or more"));
    }
    check_power(a.power_w)?;
    let (gdtf, mode, weight) = match &a.gdtf {
        Some(k) if !k.is_empty() => {
            let t = library_type(doc, k)?;
            (Some(t.key.clone()), pick_mode(t, a.mode.as_deref(), None)?, a.weight_kg.or(t.weight_kg))
        }
        _ => (None, a.mode.clone(), a.weight_kg),
    };
    let name = match a.fid {
        Some(f) => format!("Fixture {f}"),
        None => "Fixture".into(),
    };
    let p = Placement { position: a.position.unwrap_or_default(), rotation: a.rotation };
    check_zoom(doc, gdtf.as_deref(), a.manual_zoom_deg)?;
    let kind = ObjectKind::Fixture {
        manual_zoom_deg: a.manual_zoom_deg,
        aim: turned(Aim::default(), a.pan_deg, a.tilt_deg)?,
        fid: a.fid,
        cid: a.cid,
        gdtf,
        mode,
        address,
        extra_addresses: extra,
        weight_kg: weight,
        power_w: a.power_w,
        battery: a.battery,
    };
    let result = insert(ctx, a.common, &name, p, kind)?;
    if a.position.is_none() {
        let id = super::id_of(&result);
        let placement = crate::mounts::constrain(ctx.doc(), id, p, false);
        ctx.doc_mut().objects.get_mut(&id).unwrap().placement = placement;
    }
    Ok(result)
}

#[derive(Deserialize, JsonSchema)]
struct UpdateArgs {
    /// Mechanical beam angle in degrees, within the type's manual zoom range.
    manual_zoom_deg: Option<f64>,
    /// Turn of the yoke about the vertical, degrees. 0 is the GDTF's own pose.
    pan_deg: Option<f64>,
    /// Tilt of the head, degrees: 0 = beam straight down, negative towards the
    /// fixture's local -y, positive towards +y.
    tilt_deg: Option<f64>,
    /// Apply a type or mode change to the same device in all design options. Default false.
    #[serde(default)]
    all_variants: bool,
    id: Id,
    /// New FID; 0 clears it.
    fid: Option<u32>,
    /// New CID; empty string clears it.
    cid: Option<String>,
    /// Address of the first break: `1.001`, absolute number, or empty string / 0 to
    /// unpatch.
    address: Option<AddressArg>,
    /// Addresses of further breaks, in break order (0 / empty = unpatched).
    extra_addresses: Option<Vec<AddressArg>>,
    /// Fixture type key; empty string clears it. Same as `fixture.set_type`.
    #[serde(alias = "gdtf_type", alias = "type")]
    #[schemars(extend("x-aliases" = ["gdtf_type", "type"]))]
    gdtf: Option<String>,
    /// DMX mode of the type.
    mode: Option<String>,
    /// Weight in kg; 0 or less clears it.
    weight_kg: Option<f64>,
    /// Connected load in W for this fixture, instead of the type's.
    power_w: Option<f64>,
    /// `true`: runs on a battery (no connected load); `false`: on the mains even if
    /// the type is a battery fixture.
    battery: Option<bool>,
    /// Drop this fixture's own `power_w` and `battery`: the type's apply again.
    #[serde(default)]
    power_from_type: bool,
}

fn check_power(w: Option<f64>) -> Result<(), CmdError> {
    if w.is_some_and(|w| !(w >= 0.0 && w.is_finite())) {
        return Err(CmdError::invalid_args("power_w must be zero or more"));
    }
    Ok(())
}

fn update(ctx: &mut Ctx, a: UpdateArgs) -> CmdResult {
    let o = object(ctx.doc(), a.id)?;
    if !matches!(o.kind, ObjectKind::Fixture { .. }) {
        return Err(CmdError::invalid(format!("{} is not a fixture", a.id)));
    }
    if let Some(f) = a.fid.filter(|&f| f != 0) {
        check_fid(ctx.doc(), f, Some(a.id))?;
    }
    check_power(a.power_w)?;
    let address = a.address.as_ref().map(AddressArg::resolve_or_clear).transpose()?;
    let extra = match &a.extra_addresses {
        Some(v) => Some(v.iter().map(|x| x.resolve_or_clear().map(|v| v.unwrap_or(0))).collect::<Result<Vec<_>, _>>()?),
        None => None,
    };
    let current_type = match &o.kind {
        ObjectKind::Fixture { gdtf, .. } => gdtf.clone(),
        _ => None,
    };
    let new_aim = match &o.kind {
        ObjectKind::Fixture { aim, .. } => turned(*aim, a.pan_deg, a.tilt_deg)?,
        _ => Aim::default(),
    };
    check_zoom(ctx.doc(), a.gdtf.as_deref().or(current_type.as_deref()), a.manual_zoom_deg)?;
    if a.gdtf.is_some() || a.mode.is_some() {
        let key = a.gdtf.clone().or(current_type);
        apply_type(ctx.doc_mut(), a.id, key.as_deref(), a.mode.as_deref())?;
        if a.all_variants {
            let doc = ctx.doc_mut();
            let ObjectKind::Fixture { gdtf, mode, weight_kg, .. } = &doc.objects[&a.id].kind else { unreachable!() };
            for g in doc.variants.groups.values_mut() {
                for objects in g.options.values_mut().chain(g.reserved.values_mut()) {
                    if let Some(other) = objects.get_mut(&a.id)
                        && let ObjectKind::Fixture { gdtf: k, mode: m, weight_kg: w, manual_zoom_deg, .. } =
                            &mut other.kind
                    {
                        if k != gdtf {
                            *manual_zoom_deg = None;
                        }
                        k.clone_from(gdtf);
                        m.clone_from(mode);
                        *w = *weight_kg;
                    }
                }
            }
        }
    }
    let o = ctx.doc_mut().objects.get_mut(&a.id).expect("checked");
    let ObjectKind::Fixture {
        fid,
        cid,
        address: addr,
        extra_addresses,
        weight_kg,
        power_w,
        battery,
        manual_zoom_deg,
        aim,
        ..
    } = &mut o.kind
    else {
        unreachable!()
    };
    *aim = new_aim;
    if a.manual_zoom_deg.is_some() {
        *manual_zoom_deg = a.manual_zoom_deg;
    }
    if a.power_from_type {
        *power_w = None;
        *battery = None;
    }
    if let Some(w) = a.power_w {
        *power_w = Some(w);
    }
    if let Some(b) = a.battery {
        *battery = Some(b);
    }
    if let Some(w) = a.weight_kg {
        *weight_kg = (w > 0.0 && w.is_finite()).then_some(w);
    }
    if let Some(f) = a.fid {
        *fid = (f != 0).then_some(f);
    }
    if let Some(c) = a.cid {
        *cid = (!c.is_empty()).then_some(c);
    }
    if let Some(x) = address {
        *addr = x;
    }
    if let Some(x) = extra {
        *extra_addresses = x;
    }
    let doc = ctx.doc();
    Ok(fixture_json(doc, a.id))
}

/// What commands report about one fixture.
fn fixture_json(doc: &Document, id: Id) -> Value {
    let o = &doc.objects[&id];
    let ObjectKind::Fixture { fid, cid, gdtf, mode, address, weight_kg, power_w, battery, aim, .. } = &o.kind else {
        return json!({});
    };
    let problems = patch::conflicts(doc).remove(&id).unwrap_or_default();
    json!({
        "id": id, "fid": fid, "cid": cid, "gdtf": gdtf, "mode": mode,
        "address": address.map(format_address),
        "addresses": patch::address_text(o),
        "manual_zoom_deg": patch::manual_zoom(doc,o).map(|z|z.beam),
        "pan_deg": aim.pan,
        "tilt_deg": aim.tilt,
        "footprint": patch::footprint(doc, o),
        "weight_kg": weight_kg,
        "power": crate::power::of(doc, o),
        "power_w_set": power_w,
        "battery_set": battery,
        "problems": problems,
    })
}

/// Set a fixture's type and mode. The mode falls back to the old mode's name, then
/// the first mode; the weight follows the type unless it was set by hand; the
/// address stays and the list of further break addresses fits the new mode.
fn apply_type(doc: &mut Document, id: Id, key: Option<&str>, mode: Option<&str>) -> Result<(), CmdError> {
    let new_type = match key {
        Some(k) if !k.is_empty() => Some(library_type(doc, k)?.clone()),
        _ => None,
    };
    let old_weight = patch::fixture_type(doc, &doc.objects[&id]).and_then(|t| t.weight_kg);
    let o = doc.objects.get_mut(&id).expect("checked by caller");
    let ObjectKind::Fixture { gdtf, mode: m, extra_addresses, weight_kg, manual_zoom_deg, .. } = &mut o.kind else {
        return Err(CmdError::invalid(format!("{id} is not a fixture")));
    };
    if gdtf.as_deref() != new_type.as_ref().map(|t| t.key.as_str()) {
        *manual_zoom_deg = None;
    }
    let followed_type = weight_kg.is_none() || *weight_kg == old_weight;
    match &new_type {
        Some(t) => {
            *m = pick_mode(t, mode, m.as_deref())?;
            *gdtf = Some(t.key.clone());
            if followed_type {
                *weight_kg = t.weight_kg;
            }
            let breaks = t.mode_or_first(m.as_deref()).map_or(1, |x| x.footprint.len().max(1));
            extra_addresses.resize(breaks - 1, 0);
            while extra_addresses.last() == Some(&0) {
                extra_addresses.pop();
            }
        }
        None => {
            *gdtf = None;
            *m = mode.map(str::to_owned);
            extra_addresses.clear();
            if followed_type {
                *weight_kg = None;
            }
        }
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
struct SetTypeArgs {
    /// Fixtures to change. Default: the selection.
    #[serde(default)]
    ids: Vec<Id>,
    /// Fixture type key from `gdtf.library`; empty string removes the type.
    #[serde(alias = "gdtf", alias = "type")]
    #[schemars(extend("x-aliases" = ["gdtf", "type"]))]
    gdtf_type: String,
    /// Mode of the new type. Default: a mode with the old mode's name, else the first.
    mode: Option<String>,
}

fn set_type(ctx: &mut Ctx, a: SetTypeArgs) -> CmdResult {
    let ids = if a.ids.is_empty() { ctx.selection().to_vec() } else { a.ids };
    ensure_exists(ctx.doc(), &ids)?;
    let doc = ctx.doc_mut();
    for id in &ids {
        apply_type(doc, *id, Some(&a.gdtf_type), a.mode.as_deref())?;
    }
    let doc = ctx.doc();
    let conflicts = patch::conflicts(doc);
    let hit: Vec<&Id> = ids.iter().filter(|id| conflicts.contains_key(id)).collect();
    Ok(json!({ "changed": ids.len(), "conflicts": hit }))
}

#[derive(Deserialize, JsonSchema)]
struct AimArgs {
    /// Fixtures to turn. Default: the selection.
    #[serde(default)]
    ids: Vec<Id>,
    /// The point to light, world mm.
    target: P3,
}

/// The parsed meshes of fixture types and which way their heads may turn.
#[derive(Default)]
struct Lamps(std::collections::HashMap<(String, Option<String>), (stagecraft_gdtf::FixtureMesh, Reach)>);

impl Lamps {
    fn of(&mut self, doc: &Document, id: Id) -> Result<&(stagecraft_gdtf::FixtureMesh, Reach), CmdError> {
        let o = object(doc, id)?;
        let ObjectKind::Fixture { gdtf, mode, .. } = &o.kind else {
            return Err(CmdError::invalid(format!("{id} is not a fixture")));
        };
        let t = gdtf
            .as_deref()
            .and_then(|k| doc.fixture_types.get(k))
            .ok_or_else(|| CmdError::invalid(format!("{} has no fixture type to turn", o.name)))?;
        let mode = t.mode_or_first(mode.as_deref()).map(|m| m.name.clone());
        Ok(match self.0.entry((t.key.clone(), mode.clone())) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let g = doc
                    .assets
                    .get(&t.asset)
                    .and_then(|x| Gdtf::from_bytes(x.data.as_slice()).ok())
                    .ok_or_else(|| CmdError::invalid(format!("the GDTF of {} is not readable", t.key)))?;
                let remote = g.resolve_modes().iter().any(|m| m.channels.iter().any(|c| c.attribute == "Tilt"));
                let reach = if remote { Reach::Nearest } else { Reach::Upright };
                e.insert((g.mesh(mode.as_deref(), Lod::Low), reach))
            }
        })
    }

    /// Pan and tilt that light `target` (world mm), and by how many degrees they miss.
    fn aim(&mut self, doc: &Document, id: Id, target: DVec3) -> Result<(Aim, f64), CmdError> {
        let (mesh, reach) = self.of(doc, id)?;
        let world = crate::geom::world(doc, id).ok_or_else(|| CmdError::not_found("object", id))?;
        let (aim, off) = mesh.aim_at(world.inverse().transform_point3(target).as_vec3(), *reach).ok_or_else(|| {
            CmdError::invalid(format!("{} has no beam, or the target is in its lens", doc.objects[&id].name))
        })?;
        let round = |v: f64| (v * 100.0).round() / 100.0;
        Ok((Aim { pan: round(aim.pan_deg), tilt: round(aim.tilt_deg) }, round(off)))
    }
}

fn aim_of(doc: &Document, id: Id) -> Aim {
    match &doc.objects[&id].kind {
        ObjectKind::Fixture { aim, .. } => *aim,
        _ => Aim::default(),
    }
}

fn set_aim(doc: &mut Document, id: Id, new: Aim) {
    if let ObjectKind::Fixture { aim, .. } = &mut doc.objects.get_mut(&id).expect("checked").kind {
        *aim = new;
    }
}

fn aim_at(ctx: &mut Ctx, a: AimArgs) -> CmdResult {
    let ids = if a.ids.is_empty() { ctx.selection().to_vec() } else { a.ids };
    ensure_exists(ctx.doc(), &ids)?;
    if ids.is_empty() || !a.target.iter().all(|v| v.is_finite()) {
        return Err(CmdError::invalid_args("give fixtures (or select some) and a target [x, y, z]"));
    }
    let mut lamps = Lamps::default();
    let mut list = Vec::new();
    for id in ids {
        let (aim, off) = lamps.aim(ctx.doc(), id, a.target.into())?;
        set_aim(ctx.doc_mut(), id, aim);
        list.push(json!({ "id": id, "pan_deg": aim.pan, "tilt_deg": aim.tilt, "off_deg": off }));
    }
    Ok(json!({ "fixtures": list }))
}

#[derive(Deserialize, JsonSchema)]
struct OrientArgs {
    /// Fixtures to mount. Default: the selection.
    #[serde(default)]
    ids: Vec<Id>,
    /// Keeps each fixture's heading. For `free` give `rotation` instead.
    mounting: Option<Mounting>,
    /// World rotation of the base, degrees about x, y, z (Rz · Ry · Rx).
    rotation: Option<P3>,
    /// Work out pan and tilt again so a turned head lights the same point. Heads in
    /// their rest position (0/0) always follow the base. Default true.
    #[serde(default = "yes")]
    keep_light: bool,
}

fn yes() -> bool {
    true
}

fn orient(ctx: &mut Ctx, a: OrientArgs) -> CmdResult {
    /// How far along the beam the point lies that stays lit, mm.
    const THROW: f64 = 10_000.0;
    let ids = if a.ids.is_empty() { ctx.selection().to_vec() } else { a.ids };
    ensure_exists(ctx.doc(), &ids)?;
    super::annotate::ensure_unlocked(ctx.doc(), &ids)?;
    let wanted = match (a.mounting, a.rotation) {
        (Some(Mounting::Free), None) | (None, None) | (Some(_), Some(_)) => None,
        (_, Some(r)) if !r.iter().all(|v| v.is_finite()) => None,
        (m, r) => Some((m, r)),
    };
    let Some((mounting, rotation)) = wanted.filter(|_| !ids.is_empty()) else {
        return Err(CmdError::invalid_args(
            "give fixtures and either mounting (hanging, standing, sideways) or rotation",
        ));
    };
    let mut lamps = Lamps::default();
    let mut list = Vec::new();
    for id in ids {
        let doc = ctx.doc();
        let o = &doc.objects[&id];
        if !matches!(o.kind, ObjectKind::Fixture { .. }) {
            return Err(CmdError::invalid(format!("{id} is not a fixture")));
        }
        let world = crate::geom::world(doc, id).ok_or_else(|| CmdError::not_found("object", id))?;
        let aim = aim_of(doc, id);
        let lit = if a.keep_light && !aim.is_rest() {
            let beam = lamps.of(doc, id)?.0.aimed_beam(aim.into());
            beam.map(|(p, d)| world.transform_point3(p.as_dvec3()) + world.transform_vector3(d.as_dvec3()) * THROW)
        } else {
            None
        };
        let rotation = rotation
            .or_else(|| mounting.and_then(|m| mounting::rotation(m, mounting::heading(&world))))
            .expect("one of both");
        let target = crate::geom::placement_to_affine(&Placement { position: world.translation.into(), rotation });
        let local = crate::geom::local_for_world(doc, &target, o.parent, o.layer);
        let next = crate::mounts::constrain(doc, id, local, true);
        ctx.doc_mut().objects.get_mut(&id).expect("checked").placement = next;
        let doc = ctx.doc();
        let now = crate::geom::world(doc, id).expect("exists");
        if !now.matrix3.abs_diff_eq(target.matrix3, 1e-4) {
            return Err(CmdError::invalid(format!(
                "{} is held by its mount; detach it to turn the base",
                doc.objects[&id].name
            )));
        }
        if let Some(point) = lit {
            let (aim, _) = lamps.aim(doc, id, point)?;
            set_aim(ctx.doc_mut(), id, aim);
        }
        let aim = aim_of(ctx.doc(), id);
        list.push(json!({
            "id": id, "mounting": mounting::of(&now), "heading_deg": mounting::heading(&now),
            "pan_deg": aim.pan, "tilt_deg": aim.tilt,
        }));
    }
    Ok(json!({ "fixtures": list }))
}

#[derive(Deserialize, JsonSchema)]
struct NumberArgs {
    /// Fixtures in the order they get numbers.
    ids: Vec<Id>,
    start: u32,
    /// Default 1.
    #[serde(default = "one")]
    step: u32,
}

fn one() -> u32 {
    1
}

fn number(ctx: &mut Ctx, a: NumberArgs) -> CmdResult {
    let doc = ctx.doc();
    ensure_exists(doc, &a.ids)?;
    if a.start == 0 || a.step == 0 {
        return Err(CmdError::invalid_args("start and step must be at least 1"));
    }
    let fids: Vec<u32> = (0..a.ids.len() as u32).map(|i| a.start + i * a.step).collect();
    for (id, f) in a.ids.iter().zip(&fids) {
        if !matches!(doc.objects[id].kind, ObjectKind::Fixture { .. }) {
            return Err(CmdError::invalid(format!("{id} is not a fixture")));
        }
        // Clashes with fixtures outside the renumbered set are errors.
        if let Some(o) = doc
            .objects
            .values()
            .find(|o| !a.ids.contains(&o.id) && matches!(o.kind, ObjectKind::Fixture { fid: Some(x), .. } if x == *f))
        {
            return Err(CmdError::invalid(format!("FID {f} is already used by {} ({})", o.name, o.id)));
        }
    }
    let doc = ctx.doc_mut();
    for (id, f) in a.ids.iter().zip(&fids) {
        if let ObjectKind::Fixture { fid, .. } = &mut doc.objects.get_mut(id).expect("checked").kind {
            *fid = Some(*f);
        }
    }
    Ok(json!({ "fids": fids }))
}

#[derive(Deserialize, JsonSchema)]
struct ImportArgs {
    /// Path to a `.gdtf` file.
    path: Option<PathBuf>,
    /// The file's bytes, base64, instead of `path` (browser, scripts).
    data_base64: Option<String>,
    /// File name to record with `data_base64`. Default `fixture.gdtf`.
    file_name: Option<String>,
    /// Library key. Default `Manufacturer@Name` from the file. Importing a key that
    /// exists replaces that type (its fixtures follow; the symbol stays).
    key: Option<String>,
}

fn import(ctx: &mut Ctx, a: ImportArgs) -> CmdResult {
    let (file_name, bytes) = match (&a.path, &a.data_base64) {
        (Some(p), None) => {
            let bytes = std::fs::read(p).map_err(|e| CmdError::io(format!("{}: {e}", p.display())))?;
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "fixture.gdtf".into());
            (name, bytes)
        }
        (None, Some(b)) => {
            let bytes =
                crate::sheet::base64_decode(b).ok_or_else(|| CmdError::invalid_args("data_base64 is not base64"))?;
            (a.file_name.clone().unwrap_or_else(|| "fixture.gdtf".into()), bytes)
        }
        _ => return Err(CmdError::invalid_args("give either `path` or `data_base64`")),
    };
    import_bytes(ctx, &file_name, bytes, a.key.as_deref())
}

/// Put a GDTF into the library (shared by `gdtf.import`).
pub(crate) fn import_bytes(ctx: &mut Ctx, file_name: &str, bytes: Vec<u8>, key: Option<&str>) -> CmdResult {
    let (mut t, asset) = fixture_type::read_gdtf(file_name, bytes, key)?;
    let doc = ctx.doc();
    if let Some(old) = doc.fixture_types.get(&t.key) {
        if old.asset == t.asset {
            return Ok(json!({ "key": t.key, "unchanged": true, "type": type_json(doc, old) }));
        }
        // A placeholder's symbol was a stand-in; the real GDTF brings its own.
        if !old.placeholder {
            t.symbol = old.symbol.clone();
        }
        // What the user said about the type stays: battery, and power the new GDTF
        // does not give.
        t.battery = old.battery;
        t.manual_zoom_range = old.manual_zoom_range;
        if t.power_w.is_none() {
            t.power_w = old.power_w;
        }
    }
    let key = t.key.clone();
    // Fixtures whose weight followed the old type follow the new one; a weight set by
    // hand stays. Decided before the old type is gone.
    let old_weight = ctx.doc().fixture_types.get(&key).and_then(|o| o.weight_kg);
    let followed: Vec<Id> = ctx
        .doc()
        .objects
        .values()
        .filter(|o| {
            matches!(&o.kind, ObjectKind::Fixture { gdtf: Some(k), weight_kg, .. }
                if *k == key && (weight_kg.is_none() || *weight_kg == old_weight))
        })
        .map(|o| o.id)
        .collect();
    let doc = ctx.doc_mut();
    let old = doc.fixture_types.insert(key.clone(), t.clone());
    if !doc.assets.contains_key(&asset.hash) {
        doc.assets.insert(asset.hash.clone(), asset);
    }
    if let Some(old) = old {
        drop_unused_asset(doc, &old.asset);
        // Fixtures on a mode the new revision lacks move to its first mode.
        let ids: Vec<Id> = doc
            .objects
            .values()
            .filter(|o| matches!(&o.kind, ObjectKind::Fixture { gdtf: Some(k), .. } if *k == key))
            .map(|o| o.id)
            .collect();
        for id in ids {
            apply_type(doc, id, Some(&key), None)?;
        }
        for id in followed {
            if let Some(ObjectKind::Fixture { weight_kg, .. }) = doc.objects.get_mut(&id).map(|o| &mut o.kind) {
                *weight_kg = t.weight_kg;
            }
        }
    }
    let doc = ctx.doc();
    Ok(json!({ "key": key, "type": type_json(doc, &doc.fixture_types[&key]) }))
}

fn drop_unused_asset(doc: &mut Document, hash: &str) {
    if !doc.fixture_types.values().any(|t| t.asset == hash) {
        doc.assets.remove(hash);
    }
}

/// Which plan symbol a type gets: `assigned:<name>`, `gdtf_svg`, or `silhouette`.
pub fn symbol_source(t: &FixtureType) -> String {
    match (&t.symbol, t.has_plan_svg) {
        (Some(s), _) => format!("assigned:{s}"),
        (None, true) => "gdtf_svg".into(),
        (None, false) => "silhouette".into(),
    }
}

fn type_json(doc: &Document, t: &FixtureType) -> Value {
    let count = doc
        .objects
        .values()
        .filter(|o| matches!(&o.kind, ObjectKind::Fixture { gdtf: Some(k), .. } if *k == t.key))
        .count();
    let modes: Vec<Value> = t
        .modes
        .iter()
        .map(|m| json!({ "name": m.name, "footprint": m.footprint_text(), "breaks": m.footprint, "channels": m.channels }))
        .collect();
    json!({
        "key": t.key, "manufacturer": t.manufacturer, "name": t.name, "long_name": t.long_name,
        "modes": modes, "weight_kg": t.weight_kg, "power_w": t.power_w, "size_mm": t.size_mm,
        "symbol": symbol_source(t), "suggested_symbol": t.suggested_symbol, "fixtures": count,
        "file": doc.assets.get(&t.asset).map(|a| a.file_name.clone()),
        "bytes": doc.assets.get(&t.asset).map(|a| a.size),
        "warnings": t.warnings.len(),
        "placeholder": t.placeholder,
        "battery": t.battery,
        "manual_zoom_range":t.zoom_range(),
    })
}

#[derive(Deserialize, JsonSchema)]
struct NoArgs {}

#[derive(Deserialize, JsonSchema)]
struct PlaceholderMode {
    /// Mode name, e.g. `8 channel`.
    name: String,
    /// DMX channels, 1–512. Channel 1 is the dimmer.
    channels: u32,
}

#[derive(Deserialize, JsonSchema)]
struct PlaceholderArgs {
    /// Manufacturer, e.g. `Astera`.
    manufacturer: String,
    /// Fixture type name, e.g. `QuikSpot`.
    name: String,
    /// Long name. Default: manufacturer and name.
    long_name: Option<String>,
    /// Library key. Default `Manufacturer@Name`. Running it again on a placeholder's key
    /// replaces that placeholder (its fixtures keep FID, address and position); a type
    /// read from a real GDTF is never replaced. Importing the real GDTF under this key
    /// later (`gdtf.import` with `key`, `gdtf.share_add`) replaces the placeholder.
    key: Option<String>,
    /// Body size: length along x (a bar's long side), width y, height z; mm. Default
    /// 300, 300, 400. The body hangs below the hanging point, the beam points down.
    size_mm: Option<[f64; 3]>,
    /// Weight, kg, for load sums. Default: unknown.
    weight_kg: Option<f64>,
    /// Power, W. Default: unknown.
    power_w: Option<f64>,
    /// Runs on a battery (no connected load). Default false.
    #[serde(default)]
    battery: bool,
    /// Beam angle, degrees. Default 25.
    beam_angle: Option<f64>,
    /// DMX modes. Default: one mode `1 channel` (dimmer).
    #[serde(default)]
    modes: Vec<PlaceholderMode>,
    /// Built-in plan symbol (`symbol.list`), `suggested`, or empty for the outline of
    /// the box. Default: the suggestion from the name (`follow` → followspot …), else
    /// the box outline.
    symbol: Option<String>,
}

/// A GUID that depends on the key only, so the same placeholder gets the same file.
fn placeholder_id(key: &str) -> String {
    let h = crate::asset::hash_hex(format!("stagecraft placeholder {key}").as_bytes());
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap_or(0);
    }
    uuid::Builder::from_random_bytes(bytes).into_uuid().to_string()
}

fn create_placeholder(ctx: &mut Ctx, a: PlaceholderArgs) -> CmdResult {
    let manufacturer = a.manufacturer.trim().to_owned();
    let name = a.name.trim().to_owned();
    if name.is_empty() {
        return Err(CmdError::invalid_args("`name` must not be empty"));
    }
    let key = match a.key.as_deref().map(str::trim) {
        Some(k) if !k.is_empty() => k.to_owned(),
        _ => fixture_type::key_for(&manufacturer, &name),
    };
    if let Some(old) = ctx.doc().fixture_types.get(&key)
        && !old.placeholder
    {
        return Err(CmdError::invalid(format!(
            "{key} is a fixture type read from a GDTF; give the placeholder another `key`"
        )));
    }
    let size = a.size_mm.unwrap_or([300.0, 300.0, 400.0]);
    if size.iter().any(|v| !v.is_finite() || *v <= 0.0 || *v > 20_000.0) {
        return Err(CmdError::invalid_args("size_mm: three lengths above 0 and up to 20000 mm"));
    }
    for (what, v) in [("weight_kg", a.weight_kg), ("power_w", a.power_w)] {
        if v.is_some_and(|v| !v.is_finite() || v < 0.0) {
            return Err(CmdError::invalid_args(format!("{what} must be 0 or more")));
        }
    }
    let beam = a.beam_angle.unwrap_or(25.0);
    if !(0.5..=179.0).contains(&beam) {
        return Err(CmdError::invalid_args("beam_angle: 0.5 to 179 degrees"));
    }
    let mut modes: Vec<(String, u32)> = Vec::new();
    for m in &a.modes {
        let n = m.name.trim();
        if n.is_empty() || !(1..=512).contains(&m.channels) {
            return Err(CmdError::invalid_args("modes: each needs a name and 1 to 512 channels"));
        }
        if modes.iter().any(|(o, _)| o == n) {
            return Err(CmdError::invalid_args(format!("modes: `{n}` twice")));
        }
        modes.push((n.to_owned(), m.channels));
    }
    if modes.is_empty() {
        modes.push(("1 channel".into(), 1));
    }
    let long_name = a.long_name.clone().unwrap_or_else(|| format!("{manufacturer} {name}").trim().to_owned());
    let spec = stagecraft_gdtf::placeholder::Placeholder {
        manufacturer: manufacturer.clone(),
        name: name.clone(),
        long_name,
        description: "Placeholder generated by StageCraft".into(),
        fixture_type_id: placeholder_id(&key),
        size_m: size.map(|v| (v / 1000.0) as f32),
        weight_kg: a.weight_kg.map(|v| v as f32),
        power_w: a.power_w.map(|v| v as f32),
        beam_angle: beam as f32,
        modes,
    };
    let bytes = stagecraft_gdtf::placeholder::write(&spec);
    let clean = |s: &str| s.replace(['/', '\\', ':'], "_");
    let file_name = format!("{}@{} (placeholder).gdtf", clean(&manufacturer), clean(&name));
    import_bytes(ctx, &file_name, bytes, Some(&key))?;
    let t = &ctx.doc().fixture_types[&key];
    let symbol = match a.symbol.as_deref() {
        Some(s) => symbol_arg(t, s)?,
        None => t.suggested_symbol.clone(),
    };
    let t = ctx.doc_mut().fixture_types.get_mut(&key).expect("just imported");
    t.placeholder = true;
    t.symbol = symbol;
    // The arguments describe the whole placeholder: nothing carries over from the
    // one it replaces.
    t.battery = a.battery;
    t.power_w = a.power_w;
    let doc = ctx.doc();
    Ok(json!({ "key": key, "type": type_json(doc, &doc.fixture_types[&key]) }))
}

fn library(ctx: &mut Ctx, _: NoArgs) -> CmdResult {
    let doc = ctx.doc();
    let types: Vec<Value> = doc.fixture_types.values().map(|t| type_json(doc, t)).collect();
    Ok(json!({ "types": types }))
}

#[derive(Deserialize, JsonSchema)]
struct RemoveArgs {
    /// Fixture type key.
    #[serde(alias = "gdtf_type", alias = "key")]
    #[schemars(extend("x-aliases" = ["gdtf_type", "key"]))]
    r#type: String,
    /// Remove it even if fixtures use it; they lose their type.
    #[serde(default)]
    force: bool,
}

fn remove(ctx: &mut Ctx, a: RemoveArgs) -> CmdResult {
    let doc = ctx.doc();
    library_type(doc, &a.r#type)?;
    if doc
        .variants
        .groups
        .values()
        .flat_map(|g| g.options.values().chain(g.reserved.values()))
        .any(|map| map.values().any(|o| matches!(&o.kind,ObjectKind::Fixture{gdtf:Some(k),..} if *k==a.r#type)))
    {
        return Err(CmdError::invalid("fixture type still used in another design alternative"));
    }
    let users: Vec<Id> = doc
        .objects
        .values()
        .filter(|o| matches!(&o.kind, ObjectKind::Fixture { gdtf: Some(k), .. } if *k == a.r#type))
        .map(|o| o.id)
        .collect();
    if !users.is_empty() && !a.force {
        return Err(CmdError::invalid(format!("{} fixtures use {}; pass force: true", users.len(), a.r#type)));
    }
    let doc = ctx.doc_mut();
    for id in &users {
        apply_type(doc, *id, None, None)?;
    }
    let t = doc.fixture_types.remove(&a.r#type).expect("checked");
    drop_unused_asset(doc, &t.asset);
    Ok(json!({ "removed": a.r#type, "fixtures": users.len() }))
}

#[derive(Deserialize, JsonSchema)]
struct AssignArgs {
    /// Fixture type key.
    #[serde(alias = "type", alias = "gdtf")]
    #[schemars(extend("x-aliases" = ["type", "gdtf"]))]
    gdtf_type: String,
    /// Built-in symbol name (`symbol.list`), `suggested` for the type's suggestion,
    /// or empty to clear (the GDTF's own top view or the silhouette then draws).
    #[serde(default)]
    symbol: String,
}

/// A symbol argument: empty = none, `suggested` = the type's suggestion, else a
/// built-in name.
fn symbol_arg(t: &FixtureType, symbol: &str) -> Result<Option<String>, CmdError> {
    Ok(match symbol.trim() {
        "" => None,
        "suggested" => Some(t.suggested_symbol.clone().ok_or_else(|| CmdError::invalid("the type has no suggestion"))?),
        s if SYMBOLS.iter().any(|(n, _)| *n == s) => Some(s.to_owned()),
        s => {
            let names: Vec<&str> = SYMBOLS.iter().map(|(n, _)| *n).collect();
            return Err(CmdError::invalid_args(format!("no symbol `{s}`; symbols: {}", names.join(", "))));
        }
    })
}

fn assign_symbol(ctx: &mut Ctx, a: AssignArgs) -> CmdResult {
    let t = library_type(ctx.doc(), &a.gdtf_type)?;
    let name = symbol_arg(t, &a.symbol)?;
    let t = ctx.doc_mut().fixture_types.get_mut(&a.gdtf_type).expect("checked");
    t.symbol = name;
    Ok(json!({ "type": a.gdtf_type, "symbol": symbol_source(t) }))
}

fn list_symbols(_: &mut Ctx, _: NoArgs) -> CmdResult {
    Ok(json!({ "symbols": SYMBOLS.iter().map(|(n, _)| *n).collect::<Vec<_>>() }))
}

#[derive(Deserialize, JsonSchema)]
struct AutoArgs {
    /// Fixtures in patch order. Default: the selection, in the order it was made.
    #[serde(default)]
    ids: Vec<Id>,
    /// First address: `1.001`, `2.1` or absolute. Default 1.001.
    start: Option<AddressArg>,
    /// Free slots left after each fixture. Default 0.
    #[serde(default)]
    gap: u32,
}

fn auto(ctx: &mut Ctx, a: AutoArgs) -> CmdResult {
    let ids = if a.ids.is_empty() { ctx.selection().to_vec() } else { a.ids };
    let doc = ctx.doc();
    ensure_exists(doc, &ids)?;
    let ids: Vec<Id> =
        ids.into_iter().filter(|id| matches!(doc.objects[id].kind, ObjectKind::Fixture { .. })).collect();
    if ids.is_empty() {
        return Err(CmdError::invalid_args("no fixtures given or selected"));
    }
    let start = a.start.as_ref().map(AddressArg::resolve).transpose()?.unwrap_or(1);
    let except: BTreeSet<Id> = ids.iter().copied().collect();
    let mut used = patch::used(doc, &except);
    let mut cursor = start;
    let mut plan: Vec<(Id, Vec<u32>)> = Vec::new();
    for id in &ids {
        let fp = patch::footprint(doc, &doc.objects[id]);
        let mut addrs = Vec::new();
        for n in fp {
            let at = patch::next_free(&used, cursor, n)
                .ok_or_else(|| CmdError::invalid("no free DMX range left for all fixtures"))?;
            addrs.push(at);
            used.push((at, at + n - 1));
            used.sort();
            cursor = at + n + a.gap;
        }
        plan.push((*id, addrs));
    }
    let doc = ctx.doc_mut();
    for (id, addrs) in &plan {
        if let ObjectKind::Fixture { address, extra_addresses, .. } =
            &mut doc.objects.get_mut(id).expect("checked").kind
        {
            *address = addrs.first().copied();
            *extra_addresses = addrs[1..].to_vec();
        }
    }
    let doc = ctx.doc();
    let out: Vec<Value> = plan
        .iter()
        .map(|(id, _)| json!({ "id": id, "fid": fid_of(doc, *id), "address": patch::address_text(&doc.objects[id]) }))
        .collect();
    Ok(json!({ "patched": out, "next": cursor }))
}

fn fid_of(doc: &Document, id: Id) -> Option<u32> {
    match doc.objects.get(&id)?.kind {
        ObjectKind::Fixture { fid, .. } => fid,
        _ => None,
    }
}

fn check(ctx: &mut Ctx, _: NoArgs) -> CmdResult {
    let doc = ctx.doc();
    let conflicts: Vec<Value> = patch::conflicts(doc)
        .into_iter()
        .map(|(id, problems)| {
            let o = &doc.objects[&id];
            json!({ "id": id, "fid": fid_of(doc, id), "name": o.name, "address": patch::address_text(o), "problems": problems })
        })
        .collect();
    let fixtures: Vec<_> = doc.objects.values().filter(|o| matches!(o.kind, ObjectKind::Fixture { .. })).collect();
    let unpatched: Vec<Id> =
        fixtures.iter().filter(|o| patch::addresses(o).iter().all(Option::is_none)).map(|o| o.id).collect();
    let partly: Vec<Id> = fixtures
        .iter()
        .filter(|o| {
            let a = patch::addresses(o);
            let n = patch::footprint(doc, o).len();
            a.iter().any(Option::is_some) && (a.len() < n || a.iter().take(n).any(Option::is_none))
        })
        .map(|o| o.id)
        .collect();
    let untyped = fixtures.iter().filter(|o| patch::fixture_type(doc, o).is_none()).count();
    Ok(json!({
        "ok": conflicts.is_empty(),
        "conflicts": conflicts,
        "unpatched": unpatched,
        "partly_patched": partly,
        "fixtures": fixtures.len(),
        "without_type": untyped,
    }))
}

#[derive(Deserialize, JsonSchema)]
struct UpdateTypeArgs {
    /// For a manual lens, [minimum beam, maximum beam, minimum field, maximum field] in degrees.
    manual_zoom_range: Option<[f64; 4]>,
    /// Fixture type key from `gdtf.library` (`Manufacturer@Name`).
    key: String,
    /// Connected load, W. Importing a GDTF that gives one replaces it.
    power_w: Option<f64>,
    /// Runs on a battery: its fixtures need no mains and count for no connected load.
    battery: Option<bool>,
}

fn update_type(ctx: &mut Ctx, a: UpdateTypeArgs) -> CmdResult {
    let key = library_type(ctx.doc(), &a.key)?.key.clone();
    check_power(a.power_w)?;
    if a.manual_zoom_range.is_some_and(|r| !stagecraft_mvr::optics::ManualZoom::valid_range(r)) {
        return Err(CmdError::invalid_args(
            "Expected increasing beam and field angles, field at least as wide as beam",
        ));
    }
    if a.power_w.is_none() && a.battery.is_none() && a.manual_zoom_range.is_none() {
        return Err(CmdError::invalid_args("give `power_w`, `battery` or `manual_zoom_range`"));
    }
    let t = ctx.doc_mut().fixture_types.get_mut(&key).expect("checked");
    if let Some(r) = a.manual_zoom_range {
        t.manual_zoom_range = Some(r);
    }
    if let Some(w) = a.power_w {
        t.power_w = Some(w);
    }
    if let Some(b) = a.battery {
        t.battery = b;
    }
    let doc = ctx.doc();
    Ok(json!({ "key": key, "type": type_json(doc, &doc.fixture_types[&key]) }))
}

#[derive(Deserialize, JsonSchema)]
struct PowerReportArgs {
    /// Fixtures to count. Default: every fixture.
    #[serde(default)]
    ids: Vec<Id>,
}

fn power_report(ctx: &mut Ctx, a: PowerReportArgs) -> CmdResult {
    let doc = ctx.doc();
    ensure_exists(doc, &a.ids)?;
    let mut fixtures: Vec<&crate::model::Object> = if a.ids.is_empty() {
        doc.objects.values().filter(|o| matches!(o.kind, ObjectKind::Fixture { .. })).collect()
    } else {
        a.ids.iter().map(|id| &doc.objects[id]).filter(|o| matches!(o.kind, ObjectKind::Fixture { .. })).collect()
    };
    let fid = |o: &crate::model::Object| match o.kind {
        ObjectKind::Fixture { fid, .. } => fid.unwrap_or(u32::MAX),
        _ => u32::MAX,
    };
    fixtures.sort_by(|a, b| fid(a).cmp(&fid(b)).then_with(|| a.name.cmp(&b.name)));
    let report = crate::power::report(doc, fixtures.iter().copied());
    let list: Vec<Value> = fixtures
        .iter()
        .map(|o| {
            json!({ "id": o.id, "fid": fid(o).ne(&u32::MAX).then(|| fid(o)), "name": o.name,
                "circuit": o.attrs.get("circuit"), "power": crate::power::of(doc, o) })
        })
        .collect();
    Ok(json!({ "total": report.total, "circuits": report.circuits, "fixtures": list }))
}

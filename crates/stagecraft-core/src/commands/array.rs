//! A single editable model with a physical cabinet sequence and interchangeable
//! mounting hardware. Object transforms carry the whole assembly together.
use super::{
    create::{Common, insert},
    object,
};
use crate::{
    array::{self, Array, MAX_COUNT},
    command::{CmdError, CmdResult, Kind, Registry},
    engine::Ctx,
    model::{Document, Id, ObjectKind, P3, Placement},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

pub(super) fn register(r: &mut Registry) {
    r.add("array.preset_save", Kind::Edit, "Save or replace a named array configuration in this project", save_preset);
    r.add(
        "array.preset_apply",
        Kind::Edit,
        "Apply a named configuration while keeping the current mounting and yaw",
        apply_preset,
    );
    r.add("array.create", Kind::Edit, "Place a generic line array on a base or suspended from a bar", create);
    r.add("array.update", Kind::Edit, "Edit array cabinets, tilt, splay or mass in place", update);
    r.add("array.rehang", Kind::Edit, "Move an array to another support, retaining its cabinet sequence", rehang);
}

#[derive(Deserialize, JsonSchema)]
struct Config {
    /// Generic cabinet key: array8 (default), array10 or array12.
    model: Option<String>,
    /// Number of cabinets, 1..32, default 4.
    count: Option<usize>,
    /// Tilt in degrees down at the support end, -90..90.
    tilt: Option<f64>,
    /// Joint angles, top to bottom in degrees, count minus one values. Default 2 per joint.
    splay: Option<Vec<f64>>,
    /// Mass in kg of one cabinet. Zero clears an existing value.
    cabinet_kg: Option<f64>,
    /// Mass in kg of the frame or stack adapter. Zero clears an existing value.
    hardware_kg: Option<f64>,
}
impl Config {
    fn apply(self, a: &mut Array) -> Result<(), CmdError> {
        if let Some(key) = self.model
            && a.model != key
        {
            a.model = key;
            a.cabinet_kg = None;
            a.hardware_kg = None;
        }
        let count = self.count.unwrap_or(a.count());
        if !(1..=MAX_COUNT).contains(&count) {
            return Err(CmdError::invalid_args("use 1 to 32 cabinets"));
        }
        // Preserve the cabinet IDs and joints closest to the support.
        if !a.flown {
            a.cabinets.reverse();
            a.splay.reverse();
        }
        a.cabinets.truncate(count);
        while a.cabinets.len() < count {
            a.cabinets.push(a.next_id);
            a.next_id = a.next_id.checked_add(1).ok_or_else(|| CmdError::invalid_args("invalid array sequence"))?;
        }
        a.splay.resize(count - 1, 2.);
        if !a.flown {
            a.cabinets.reverse();
            a.splay.reverse();
        }
        if let Some(s) = self.splay {
            a.splay = s;
        }
        if let Some(t) = self.tilt {
            a.tilt = t;
        }
        if let Some(m) = self.cabinet_kg {
            a.cabinet_kg = (m != 0.).then_some(m);
        }
        if let Some(m) = self.hardware_kg {
            a.hardware_kg = (m != 0.).then_some(m);
        }
        if !a.valid() {
            return Err(CmdError::invalid_args(
                "check array model, tilt, non-negative weights and one permitted splay angle per joint",
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize, JsonSchema)]
struct Create {
    #[serde(flatten)]
    common: Common,
    #[serde(flatten)]
    config: Config,
    /// Base position in layer mm for free placement. On a bar, x specifies distance along it.
    position: Option<P3>,
    /// Position along a truss from its start or batten from its centre, mm. Default centre.
    along: Option<f64>,
    /// Horizontal rotation in degrees relative to the parent.
    yaw: Option<f64>,
}
#[derive(Deserialize, JsonSchema)]
struct Update {
    id: Id,
    #[serde(flatten)]
    config: Config,
    /// Horizontal rotation in degrees relative to the parent.
    yaw: Option<f64>,
}
#[derive(Deserialize, JsonSchema)]
struct Rehang {
    id: Id,
    /// A truss, batten, subwoofer or distance pole.
    parent: Id,
    /// Along a truss from its start or batten from its centre, mm. Default centre.
    along: Option<f64>,
}
fn mount(doc: &Document, id: Id, along: Option<f64>) -> Result<(bool, P3), CmdError> {
    let o = object(doc, id)?;
    let checked = |lo: f64, hi: f64| {
        let at = along.unwrap_or((lo + hi) / 2.);
        if (lo..=hi).contains(&at) {
            Ok(at)
        } else {
            Err(CmdError::invalid_args("array mounting point is outside support"))
        }
    };
    match &o.kind {
        ObjectKind::Truss { profile, length } => {
            Ok((true, [checked(0., *length)?, 0., -crate::catalog::truss_profile_or_fallback(profile).height / 2.]))
        }
        ObjectKind::Batten { length, .. } => Ok((true, [checked(-length / 2., length / 2.)?, 0., -60.])),
        _ => match crate::props::spec(o) {
            Some((p, [_, _, h])) if matches!(p.key, "sub" | "pole") => Ok((false, [0., 0., h])),
            _ => Err(CmdError::invalid_args("choose a truss, batten, subwoofer or distance pole")),
        },
    }
}
pub(super) fn kind(a: &Array) -> ObjectKind {
    ObjectKind::Model { parts: vec![], bounds: a.bounds() }
}
fn create(ctx: &mut Ctx, mut args: Create) -> CmdResult {
    let (flown, position) = if let Some(parent) = args.common.parent {
        args.common.inherit_variant = true;
        mount(ctx.doc(), parent, args.along.or(args.position.map(|p| p[0])))?
    } else {
        (false, args.position.unwrap_or_default())
    };
    let mut a = Array::new("array8", 4, flown).unwrap();
    args.config.apply(&mut a)?;
    let placement = Placement { position, rotation: [0., 0., args.yaw.unwrap_or_default()] };
    let out = insert(ctx, args.common, a.profile().name, placement, kind(&a))?;
    let id = super::id_of(&out);
    ctx.doc_mut().objects.get_mut(&id).unwrap().attrs.insert(array::ATTR.into(), json!(a).to_string());
    Ok(out)
}
fn read(doc: &Document, id: Id) -> Result<Array, CmdError> {
    super::annotate::ensure_unlocked(doc, &[id])?;
    array::spec(object(doc, id)?).ok_or_else(|| CmdError::invalid_args("expected a line array"))
}
fn update(ctx: &mut Ctx, args: Update) -> CmdResult {
    let mut a = read(ctx.doc(), args.id)?;
    let old_name = a.profile().name;
    args.config.apply(&mut a)?;
    let o = ctx.doc_mut().objects.get_mut(&args.id).unwrap();
    if let Some(yaw) = args.yaw {
        o.placement.rotation[2] = yaw;
    }
    if o.name == old_name {
        o.name = a.profile().name.into();
    }
    o.kind = kind(&a);
    o.attrs.insert(array::ATTR.into(), json!(a).to_string());
    Ok(json!({"id":args.id}))
}
fn rehang(ctx: &mut Ctx, args: Rehang) -> CmdResult {
    let mut a = read(ctx.doc(), args.id)?;
    let doc = ctx.doc();
    if args.parent == args.id || doc.is_ancestor(args.id, args.parent) {
        return Err(CmdError::invalid_args("attachment cycle"));
    }
    let (flown, position) = mount(doc, args.parent, args.along)?;
    change_support(&mut a, flown)?;
    let layer = doc.objects[&args.parent].layer;
    let o = ctx.doc_mut().objects.get_mut(&args.id).unwrap();
    o.parent = Some(args.parent);
    o.layer = layer;
    o.placement = Placement { position, rotation: [0., 0., o.placement.rotation[2]] };
    o.attrs.remove("missing_mount");
    o.attrs.remove("missing_mount_local");
    o.kind = kind(&a);
    o.attrs.insert(array::ATTR.into(), json!(a).to_string());
    Ok(json!({"id":args.id,"flown":flown}))
}

fn change_support(a: &mut Array, flown: bool) -> Result<(), CmdError> {
    if a.flown != flown {
        // Preserve the physical top-to-bottom order and individual cabinet angles.
        let sum = a.splay.iter().sum::<f64>();
        let tilt = a.tilt + if flown { -sum } else { sum };
        if tilt.abs() > 90. {
            return Err(CmdError::invalid_args("adjust array tilt before changing support"));
        }
        a.tilt = tilt;
        a.flown = flown;
        a.hardware_kg = None;
    }
    Ok(())
}
#[derive(Deserialize, JsonSchema)]
struct PresetArgs {
    id: Id,
    /// A nonempty project-local preset name.
    name: String,
}
fn save_preset(ctx: &mut Ctx, args: PresetArgs) -> CmdResult {
    let name = args.name.trim();
    if name.is_empty() {
        return Err(CmdError::invalid_args("empty array preset name"));
    }
    let a = array::spec(object(ctx.doc(), args.id)?).ok_or_else(|| CmdError::invalid_args("expected a line array"))?;
    ctx.doc_mut().array_presets.insert(name.to_owned(), a);
    Ok(json!({"name":name}))
}
fn apply_preset(ctx: &mut Ctx, args: PresetArgs) -> CmdResult {
    let name = args.name.trim();
    let mut preset =
        ctx.doc().array_presets.get(name).ok_or_else(|| CmdError::not_found("array preset", name))?.clone();
    let current = read(ctx.doc(), args.id)?;
    if !preset.valid() {
        return Err(CmdError::invalid_args("invalid array preset"));
    }
    change_support(&mut preset, current.flown)?;
    let config = Config {
        count: Some(preset.count()),
        model: Some(preset.model),
        tilt: Some(preset.tilt),
        splay: Some(preset.splay),
        cabinet_kg: Some(preset.cabinet_kg.unwrap_or_default()),
        hardware_kg: Some(preset.hardware_kg.unwrap_or_default()),
    };
    update(ctx, Update { id: args.id, config, yaw: None })
}

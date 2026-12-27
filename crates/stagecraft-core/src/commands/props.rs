use super::{
    create::{Common, insert, positive},
    layer_or_default, object,
};
use crate::{
    command::{CmdError, CmdResult, Kind, Registry},
    engine::Ctx,
    geom,
    model::{Id, ObjectKind, P3, Placement},
    props::{CATALOG, COVER, mount_point, spec},
};
use glam::DVec3;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

pub(super) fn register(r: &mut Registry) {
    r.add(
        "prop.create",
        Kind::Edit,
        "Place a catalog prop, automatically resting on a platform at floor level",
        create,
    );
    r.add("prop.update", Kind::Edit, "Resize a catalog prop and move attached objects with its top", update);
    r.add("prop.replace", Kind::Edit, "Replace a catalog model while preserving the socket and orientation", replace);
    r.add(
        "prop.cover",
        Kind::Edit,
        "Put fabric covers on chairs (stretch covers) and tables (cloths), or take them off",
        cover,
    );
    r.add("prop.mount", Kind::Edit, "Align a socket or model base with the top of a support", mount);
}
#[derive(Deserialize, JsonSchema)]
struct Create {
    #[serde(flatten)]
    common: Common,
    /// Catalog key, e.g. top12, tripod, plant_m.
    preset: String,
    /// Parent or layer coordinates in mm. Defaults to parent mount or origin.
    position: Option<P3>,
    /// Width, depth, height in mm. Defaults to catalog size.
    size: Option<P3>,
}
fn model([w, d, h]: P3) -> Result<ObjectKind, CmdError> {
    for n in [w, d, h] {
        positive("size", n)?;
    }
    Ok(ObjectKind::Model { parts: vec![], bounds: [[-w / 2., -d / 2., 0.], [w / 2., d / 2., h]] })
}
/// Highest stage deck beneath a plan point, including rotated and stacked decks.
fn deck_at(doc: &crate::Document, layer: Id, point: DVec3) -> Option<(Id, DVec3)> {
    doc.objects
        .values()
        .filter(|o| o.layer == layer)
        .filter_map(|o| {
            let ObjectKind::Platform { width, depth, height, .. } = o.kind else { return None };
            let w = geom::world(doc, o.id)?;
            let p = w.inverse().transform_point3(point);
            let top = w.transform_point3(DVec3::new(p.x, p.y, height));
            (p.x.abs() <= width / 2. && p.y.abs() <= depth / 2.).then_some((o.id, top))
        })
        .max_by(|a, b| a.1.z.total_cmp(&b.1.z))
}

/// A copied prop may be standing on a different deck from the original.
/// Keep any deliberate clearance and leave non-deck attachments alone.
pub(super) fn reseat(doc: &mut crate::Document, id: Id) -> Result<(), CmdError> {
    let obj = object(doc, id)?;
    if spec(obj).is_none() {
        return Ok(());
    }
    let clearance = match obj.parent {
        Some(p) => match object(doc, p)?.kind {
            ObjectKind::Platform { height, .. } => obj.placement.position[2] - height,
            _ => return Ok(()),
        },
        None if obj.placement.position[2].abs() < 1e-6 => 0.,
        None => return Ok(()),
    };
    let layer = obj.layer;
    let mut world = geom::world(doc, id).ok_or_else(|| CmdError::invalid("invalid row placement"))?;
    let mut point = world.translation;
    point.z = doc.layers[&layer].elevation;
    let parent = match deck_at(doc, layer, point) {
        Some((deck, top)) => {
            if doc.is_ancestor(id, deck) {
                return Err(CmdError::invalid("row attachment cycle"));
            }
            point = top;
            Some(deck)
        }
        None => None,
    };
    point.z += clearance;
    world.translation = point;
    let local = geom::local_for_world(doc, &world, parent, layer);
    let obj = doc.objects.get_mut(&id).unwrap();
    obj.parent = parent;
    obj.placement = local;
    Ok(())
}
fn create(ctx: &mut Ctx, mut a: Create) -> CmdResult {
    let preset = CATALOG.iter().find(|p| p.key == a.preset).ok_or_else(|| CmdError::invalid_args("unknown preset"))?;
    let doc = ctx.doc();
    let mut placement = Placement {
        position: a.position.or_else(|| mount_point(doc, a.common.parent?)).unwrap_or_default(),
        ..Default::default()
    };
    if a.common.parent.is_none() && placement.position[2] == 0. {
        let layer = layer_or_default(doc, a.common.layer.as_deref())?;
        let [x, y, _] = placement.position;
        let point = DVec3::new(x, y, doc.layers[&layer].elevation);
        if let Some((id, top)) = deck_at(doc, layer, point) {
            a.common.parent = Some(id);
            placement = geom::local_for_world(doc, &glam::DAffine3::from_translation(top), Some(id), layer);
        }
    }
    let out = insert(ctx, a.common, preset.name, placement, model(a.size.unwrap_or(preset.size))?)?;
    let id: Id = serde_json::from_value(out["id"].clone()).expect("inserted id");
    ctx.doc_mut().objects.get_mut(&id).unwrap().attrs.insert("prop.preset".into(), a.preset);
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
struct Update {
    id: Id,
    /// Width, depth, height in mm.
    size: P3,
}
fn update(ctx: &mut Ctx, a: Update) -> CmdResult {
    let (_, old) = spec(object(ctx.doc(), a.id)?).ok_or_else(|| CmdError::invalid_args("expected a catalog prop"))?;
    let kind = model(a.size)?;
    let doc = ctx.doc_mut();
    doc.objects.get_mut(&a.id).unwrap().kind = kind;
    for id in doc.children(a.id) {
        let child = doc.objects.get_mut(&id).unwrap();
        child.placement.position[2] += a.size[2] - old[2];
    }
    crate::mounts::refresh(doc, a.id);
    Ok(json!({}))
}

#[derive(Deserialize, JsonSchema)]
struct Cover {
    /// Chairs and tables from the library. Default: the selection.
    #[serde(default)]
    ids: Vec<Id>,
    /// `#RRGGBB`. Default: the colour it has, else a warm white.
    color: Option<String>,
    /// Take the cover off.
    #[serde(default)]
    remove: bool,
}
fn cover(ctx: &mut Ctx, a: Cover) -> CmdResult {
    if a.color.as_deref().is_some_and(|c| crate::model::parse_color(c).is_none()) {
        return Err(CmdError::invalid_args("color must be #RRGGBB"));
    }
    let ids = if a.ids.is_empty() { ctx.selection().to_vec() } else { a.ids };
    if ids.is_empty() {
        return Err(CmdError::invalid_args("give chairs or tables, or select some"));
    }
    super::annotate::ensure_unlocked(ctx.doc(), &ids)?;
    for &id in &ids {
        if !spec(object(ctx.doc(), id)?).is_some_and(|(p, _)| p.coverable()) {
            return Err(CmdError::invalid_args("only chairs and tables from the library take a cover"));
        }
    }
    for id in &ids {
        let attrs = &mut ctx.doc_mut().objects.get_mut(id).unwrap().attrs;
        if a.remove {
            attrs.remove(COVER);
        } else if a.color.is_some() || !attrs.contains_key(COVER) {
            attrs.insert(COVER.into(), a.color.clone().unwrap_or_else(|| "#f1ede4".into()));
        }
    }
    Ok(json!({ "covered": if a.remove { 0 } else { ids.len() } }))
}

#[derive(Deserialize, JsonSchema)]
struct Mount {
    id: Id,
    parent: Id,
}
fn mount(ctx: &mut Ctx, a: Mount) -> CmdResult {
    super::annotate::ensure_unlocked(ctx.doc(), &[a.id])?;
    crate::mounts::rehang(ctx.doc_mut(), a.id, a.parent, None)?;
    Ok(json!({}))
}

#[derive(Deserialize, JsonSchema)]
struct Replace {
    id: Id,
    /// New catalog key. Supply either preset or model_id.
    preset: Option<String>,
    /// Imported model to copy, including its socket, without moving the original.
    model_id: Option<Id>,
    /// Replace the same object in inactive variants too. Default false.
    #[serde(default)]
    all_variants: bool,
}

fn socket_override(obj: &crate::Object) -> Option<P3> {
    obj.attrs.get("mount.socket").and_then(|v| serde_json::from_str(v).ok())
}

fn base(kind: &ObjectKind) -> P3 {
    match kind {
        ObjectKind::Model { bounds: [lo, hi], .. } => [(lo[0] + hi[0]) / 2., (lo[1] + hi[1]) / 2., lo[2]],
        _ => [0.; 3],
    }
}

fn replace(ctx: &mut Ctx, a: Replace) -> CmdResult {
    super::annotate::ensure_unlocked(ctx.doc(), &[a.id])?;
    let (kind, name, socket, weight) = match (&a.preset, a.model_id) {
        (Some(key), None) => {
            let p = CATALOG.iter().find(|p| p.key == key).ok_or_else(|| CmdError::invalid_args("unknown preset"))?;
            (model(p.size)?, p.name.to_owned(), None, None)
        }
        (None, Some(id)) if id != a.id => {
            let source = object(ctx.doc(), id)?;
            if !matches!(&source.kind,ObjectKind::Model{parts,..} if !parts.is_empty()) {
                return Err(CmdError::invalid_args("model_id must refer to an imported model"));
            }
            (
                source.kind.clone(),
                source.name.clone(),
                socket_override(source).or_else(|| crate::props::saved_socket(ctx.doc(), &source.kind)),
                source.attrs.get("weight_kg").cloned(),
            )
        }
        _ => return Err(CmdError::invalid_args("choose one preset or a separate imported model")),
    };
    let new_socket = socket.unwrap_or_else(|| base(&kind));
    let ObjectKind::Model { bounds: new_bounds, .. } = &kind else { unreachable!() };
    let apply = |objects: &mut imbl::OrdMap<Id, crate::Object>| -> Result<(), CmdError> {
        let obj = objects.get_mut(&a.id).ok_or_else(|| CmdError::invalid_args("missing object"))?;
        if obj.attrs.contains_key(crate::array::ATTR) {
            return Err(CmdError::invalid_args("use array.update for line arrays"));
        }
        let ObjectKind::Model { bounds, .. } = obj.kind else { return Err(CmdError::invalid_args("expected a model")) };
        if spec(obj).is_none_or(|(p, _)| obj.name == p.name) {
            obj.name = name.clone();
        }
        let old_socket = socket_override(obj).unwrap_or_else(|| base(&obj.kind));
        // T' * new_socket = T * old_socket in the existing parent frame.
        let delta = DVec3::from(old_socket) - DVec3::from(new_socket);
        obj.placement.position = geom::placement_to_affine(&obj.placement).transform_point3(delta).to_array();
        obj.kind = kind.clone();
        obj.attrs.remove("weight_kg");
        if let Some(value) = &weight {
            obj.attrs.insert("weight_kg".into(), value.clone());
        }
        obj.attrs.remove("prop.preset");
        obj.attrs.remove("mount.socket");
        if let Some(key) = &a.preset {
            obj.attrs.insert("prop.preset".into(), key.clone());
        }
        if let Some(socket) = socket {
            obj.attrs.insert("mount.socket".into(), json!(socket).to_string());
        }
        let children: Vec<_> = objects.values().filter(|o| o.parent == Some(a.id)).map(|o| o.id).collect();
        for id in children {
            objects.get_mut(&id).unwrap().placement.position[2] += new_bounds[1][2] - bounds[1][2];
        }
        Ok(())
    };
    let doc = ctx.doc_mut();
    apply(&mut doc.objects)?;
    if a.all_variants {
        for group in doc.variants.groups.values_mut() {
            for objects in group.options.values_mut().filter(|m| m.contains_key(&a.id)) {
                apply(objects)?;
            }
        }
    }
    Ok(json!({}))
}

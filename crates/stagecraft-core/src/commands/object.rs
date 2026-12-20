use std::collections::HashMap;

use glam::{DAffine3, DQuat, DVec3};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::{detail, ensure_exists, layer_or_default, object, resolve_layer, resolve_tag, summary, top_level};
use crate::command::{CmdError, CmdResult, Kind, Registry};
use crate::engine::Ctx;
use crate::geom::{local_for_world, world};
use crate::model::{Document, Id, P3};

pub(super) fn register(r: &mut Registry) {
    r.add("object.list", Kind::Query, "List objects, filtered by layer, tag, type or parent", list);
    r.add("object.get", Kind::Query, "Everything about one object, with world placement and children", get);
    r.add("object.delete", Kind::Edit, "Delete objects; children are detached or deleted", delete);
    r.add("object.rename", Kind::Edit, "Rename an object", rename);
    r.add("object.move", Kind::Edit, "Move objects by a world-space offset; attached objects come along", move_by);
    r.add("object.rotate", Kind::Edit, "Rotate objects about a world axis through a pivot", rotate);
    r.add(
        "object.set_placement",
        Kind::Edit,
        "Set an object's placement relative to its parent (or layer)",
        set_placement,
    );
    r.add("object.set_layer", Kind::Edit, "Move objects to another layer", set_layer);
    r.add("object.attach", Kind::Edit, "Attach objects to a parent (fixture to truss, truss to batten …)", attach);
    r.add("object.detach", Kind::Edit, "Detach objects from their parent", detach);
    r.add("object.duplicate", Kind::Edit, "Copy objects with everything attached to them", duplicate);
}

#[derive(Deserialize, JsonSchema)]
struct ListArgs {
    /// Layer id or name.
    layer: Option<String>,
    /// Tag id or name.
    tag: Option<String>,
    /// Object type: floor, wall, truss, fixture, proscenium, curtain, wing_set, masking,
    /// batten, platform, truss_node, truss_run, support, hoist, ceiling.
    #[serde(rename = "type")]
    kind: Option<String>,
    /// Only direct children of this object.
    parent: Option<Id>,
    /// Only objects without a parent.
    #[serde(default)]
    roots_only: bool,
}

fn list(ctx: &mut Ctx, a: ListArgs) -> CmdResult {
    let doc = ctx.doc();
    let layer = a.layer.as_deref().map(|l| resolve_layer(doc, l)).transpose()?;
    let tag = match &a.tag {
        Some(t) => Some(resolve_tag(doc, t).ok_or_else(|| CmdError::not_found("tag", t))?),
        None => None,
    };
    let v: Vec<_> = doc
        .objects
        .values()
        .filter(|o| layer.is_none_or(|l| o.layer == l))
        .filter(|o| tag.is_none_or(|t| o.tags.contains(&t)))
        .filter(|o| a.kind.as_deref().is_none_or(|k| o.kind.type_name() == k))
        .filter(|o| a.parent.is_none_or(|p| o.parent == Some(p)))
        .filter(|o| !a.roots_only || o.parent.is_none())
        .map(|o| summary(doc, o))
        .collect();
    Ok(json!(v))
}

#[derive(Deserialize, JsonSchema)]
struct IdArg {
    id: Id,
}

fn get(ctx: &mut Ctx, a: IdArg) -> CmdResult {
    let doc = ctx.doc();
    Ok(detail(doc, object(doc, a.id)?))
}

#[derive(Deserialize, JsonSchema, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
enum ChildPolicy {
    /// Children stay where they are in the world and lose their parent.
    #[default]
    Detach,
    /// Children are deleted too.
    Delete,
}

#[derive(Deserialize, JsonSchema)]
struct DeleteArgs {
    /// Keep removed variant fixtures' DMX slots reserved in this option. Default false.
    #[serde(default)]
    reserve_patch: bool,
    ids: Vec<Id>,
    /// What happens to objects attached to a deleted one. Default detach.
    #[serde(default)]
    children: ChildPolicy,
}

fn delete(ctx: &mut Ctx, a: DeleteArgs) -> CmdResult {
    ensure_exists(ctx.doc(), &a.ids)?;
    super::annotate::ensure_unlocked(ctx.doc(), &a.ids)?;
    let doc = ctx.doc();
    let mut doomed: Vec<Id> = Vec::new();
    for &id in &a.ids {
        if a.children == ChildPolicy::Delete {
            let group = super::variant::owner(doc, id);
            let mut stack = vec![id];
            while let Some(node) = stack.pop() {
                doomed.push(node);
                stack
                    .extend(doc.children(node).into_iter().filter(|child| super::variant::owner(doc, *child) == group));
            }
        } else {
            doomed.push(id);
        }
    }
    doomed.sort();
    doomed.dedup();
    // Surviving direct children of doomed objects, with their world transform.
    let orphans: Vec<(Id, DAffine3)> = doc
        .objects
        .values()
        .filter(|o| o.parent.is_some_and(|p| doomed.binary_search(&p).is_ok()))
        .filter(|o| doomed.binary_search(&o.id).is_err())
        .map(|o| (o.id, world(doc, o.id).expect("exists")))
        .collect();
    let doc = ctx.doc_mut();
    for (id, w) in &orphans {
        let layer = doc.objects[id].layer;
        let local = local_for_world(doc, w, None, layer);
        let parent = doc.objects[id].parent.expect("orphan");
        let external = super::variant::owner(doc, parent) != super::variant::owner(doc, *id)
            || crate::mounts::constraint(doc, *id).is_some();
        let o = doc.objects.get_mut(id).expect("exists");
        if external {
            o.attrs.insert("missing_mount".into(), parent.to_string());
            o.attrs.insert("missing_mount_local".into(), serde_json::to_string(&o.placement).unwrap());
        }
        o.parent = None;
        o.placement = local;
    }
    doc.library.remove_members(&doomed);
    for id in &doomed {
        super::variant::remove(doc, *id, a.reserve_patch);
        doc.objects.remove(id);
    }
    let dims: Vec<Id> =
        doc.dimensions.values().filter(|d| doomed.iter().any(|id| d.uses_object(*id))).map(|d| d.id).collect();
    for d in dims {
        doc.dimensions.remove(&d);
    }
    Ok(json!({ "deleted": doomed, "detached": orphans.iter().map(|o| o.0).collect::<Vec<_>>() }))
}

#[derive(Deserialize, JsonSchema)]
struct RenameArgs {
    id: Id,
    name: String,
}

fn rename(ctx: &mut Ctx, a: RenameArgs) -> CmdResult {
    object(ctx.doc(), a.id)?;
    ctx.doc_mut().objects.get_mut(&a.id).expect("checked").name = a.name;
    Ok(json!({}))
}

/// Rules applied to top-level transforms. Row edits reseat props on their destination decks.
#[derive(Clone, Copy, PartialEq)]
enum Transform {
    Move,
    Rotate,
    Row,
}

/// Applies `f` to the world transform of each top-level object and writes back local
/// placements. Descendants follow because their placements are relative.
///
/// Walls and floors that follow the sketch move by dragging their sketch points instead,
/// so constraints hold (a fixed corner stays put).
fn transform_world(
    doc: &mut Document,
    ids: &[Id],
    mode: Transform,
    f: impl Fn(DAffine3) -> DAffine3,
) -> Result<(), CmdError> {
    let (linked, free): (Vec<Id>, Vec<Id>) =
        top_level(doc, ids).into_iter().partition(|id| doc.objects[id].sketch.is_some());
    if !linked.is_empty() {
        let plan = |p: [f64; 2]| {
            let q = f(DAffine3::from_translation(DVec3::new(p[0], p[1], 0.0))).translation;
            [q.x, q.y]
        };
        // A pure height change leaves the sketch alone.
        let moves_plan = [[0.0, 0.0], [1000.0, 0.0], [0.0, 1000.0]].into_iter().any(|p| {
            let q = plan(p);
            (q[0] - p[0]).abs() > 1e-9 || (q[1] - p[1]).abs() > 1e-9
        });
        if moves_plan {
            crate::sketch::transform_linked(doc, &linked, plan)?;
        }
        // Their placement z (base or top height) is their own: it takes the vertical part.
        for id in &linked {
            let z = world(doc, *id).expect("exists").translation;
            let dz = f(DAffine3::from_translation(z)).translation.z - z.z;
            if dz.abs() > 1e-9 {
                doc.objects.get_mut(id).expect("exists").placement.position[2] += dz;
            }
        }
    }
    for id in free {
        let w = world(doc, id).expect("exists");
        let (parent, layer) = {
            let o = &doc.objects[&id];
            (o.parent, o.layer)
        };
        let local = local_for_world(doc, &f(w), parent, layer);
        // Row edits reseat props on their destination deck after translation.
        let local = if mode == Transform::Row
            && crate::props::spec(&doc.objects[&id]).is_some()
            && matches!(crate::mounts::constraint(doc, id), Some(crate::mounts::Constraint::Surface { .. }))
        {
            local
        } else {
            crate::mounts::constrain(doc, id, local, mode == Transform::Rotate)
        };
        doc.objects.get_mut(&id).expect("exists").placement = local;
    }
    Ok(())
}

#[derive(Deserialize, JsonSchema)]
struct MoveArgs {
    ids: Vec<Id>,
    /// World-space offset in mm.
    delta: P3,
}

fn move_by(ctx: &mut Ctx, a: MoveArgs) -> CmdResult {
    ensure_exists(ctx.doc(), &a.ids)?;
    super::annotate::ensure_unlocked(ctx.doc(), &a.ids)?;
    let t = DAffine3::from_translation(DVec3::from_array(a.delta));
    transform_world(ctx.doc_mut(), &a.ids, Transform::Move, |w| t * w)?;
    Ok(json!({}))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum RotationAxis {
    X,
    Y,
    Z,
}

#[derive(Deserialize, JsonSchema)]
struct RotateArgs {
    /// World axis, default z.
    axis: Option<RotationAxis>,
    ids: Vec<Id>,
    /// Degrees, counter-clockwise looking from the positive axis toward the pivot.
    angle: f64,
    /// World point the axis goes through, mm. Default: the centre of the
    /// objects' positions.
    pivot: Option<P3>,
}

fn rotate(ctx: &mut Ctx, a: RotateArgs) -> CmdResult {
    ensure_exists(ctx.doc(), &a.ids)?;
    super::annotate::ensure_unlocked(ctx.doc(), &a.ids)?;
    let doc = ctx.doc();
    let pivot = match a.pivot {
        Some(p) => DVec3::from_array(p),
        None => {
            let tops = top_level(doc, &a.ids);
            let sum: DVec3 = tops.iter().map(|&id| world(doc, id).expect("exists").translation).sum();
            sum / tops.len().max(1) as f64
        }
    };
    let axis = match a.axis.unwrap_or(RotationAxis::Z) {
        RotationAxis::X => DVec3::X,
        RotationAxis::Y => DVec3::Y,
        RotationAxis::Z => DVec3::Z,
    };
    if axis != DVec3::Z && a.ids.iter().any(|id| doc.objects[id].sketch.is_some()) {
        return Err(CmdError::invalid_args("Sketch objects can only rotate around Z"));
    }
    let r = DAffine3::from_translation(pivot)
        * DAffine3::from_quat(DQuat::from_axis_angle(axis, a.angle.to_radians()))
        * DAffine3::from_translation(-pivot);
    transform_world(ctx.doc_mut(), &a.ids, Transform::Rotate, |w| r * w)?;
    Ok(json!({ "pivot": pivot.to_array() }))
}

#[derive(Deserialize, JsonSchema)]
struct SetPlacementArgs {
    id: Id,
    /// mm, relative to the parent (or the layer for roots).
    position: Option<P3>,
    /// Degrees about x, y, z, applied as Rz · Ry · Rx.
    rotation: Option<P3>,
}

fn set_placement(ctx: &mut Ctx, a: SetPlacementArgs) -> CmdResult {
    object(ctx.doc(), a.id)?;
    super::annotate::ensure_unlocked(ctx.doc(), &[a.id])?;
    let mut next = ctx.doc().objects[&a.id].placement;
    if let Some(p) = a.position {
        next.position = p;
    }
    if let Some(r) = a.rotation {
        next.rotation = r;
    }
    let next = crate::mounts::constrain(ctx.doc(), a.id, next, a.position.is_none());
    ctx.doc_mut().objects.get_mut(&a.id).expect("checked").placement = next;
    // Sketch-backed walls and floors keep only their height; x, y and rotation come
    // from the sketch.
    crate::sketch::sync_objects(ctx.doc_mut(), &[a.id]);
    Ok(json!(ctx.doc().objects[&a.id].placement))
}

#[derive(Deserialize, JsonSchema)]
struct SetLayerArgs {
    ids: Vec<Id>,
    /// Layer id or name.
    layer: String,
    /// Keep world position (default true). Otherwise roots jump by the elevation
    /// difference.
    #[serde(default = "yes")]
    keep_world: bool,
}

fn yes() -> bool {
    true
}

fn set_layer(ctx: &mut Ctx, a: SetLayerArgs) -> CmdResult {
    ensure_exists(ctx.doc(), &a.ids)?;
    let layer = resolve_layer(ctx.doc(), &a.layer)?;
    let doc = ctx.doc_mut();
    for id in &a.ids {
        let w = world(doc, *id).expect("exists");
        let parent = doc.objects[id].parent;
        let o = doc.objects.get_mut(id).expect("exists");
        if o.layer != layer {
            // Its edges stay in the old layer's sketch.
            o.sketch = None;
        }
        o.layer = layer;
        if a.keep_world && parent.is_none() {
            let local = local_for_world(doc, &w, None, layer);
            doc.objects.get_mut(id).expect("exists").placement = local;
        }
    }
    Ok(json!({}))
}

#[derive(Deserialize, JsonSchema)]
struct AttachArgs {
    ids: Vec<Id>,
    parent: Id,
    /// Keep the objects where they are in the world (default true). If false, their
    /// current placement is reused as the placement relative to the parent.
    #[serde(default = "yes")]
    keep_world: bool,
}

fn attach(ctx: &mut Ctx, a: AttachArgs) -> CmdResult {
    let doc = ctx.doc();
    ensure_exists(doc, &a.ids)?;
    object(doc, a.parent)?;
    super::annotate::ensure_unlocked(doc, &a.ids)?;
    for &id in &a.ids {
        if doc.objects[&id].attrs.contains_key(crate::array::ATTR) {
            return Err(CmdError::invalid_args("use array.rehang to change array hardware"));
        }
        if doc.objects[&id].sketch.is_some() {
            return Err(CmdError::invalid(format!(
                "{} follows the layer sketch and cannot hang on another object; sketch.unlink it first",
                doc.objects[&id].name
            )));
        }
        if doc.is_ancestor(id, a.parent) {
            return Err(CmdError::invalid(format!("attaching {id} to {} would make a loop", a.parent)));
        }
    }
    let doc = ctx.doc_mut();
    for id in &a.ids {
        let w = world(doc, *id).expect("exists");
        let layer = doc.objects[id].layer;
        let local =
            if a.keep_world { local_for_world(doc, &w, Some(a.parent), layer) } else { doc.objects[id].placement };
        let o = doc.objects.get_mut(id).expect("exists");
        o.attrs.remove("missing_mount");
        o.attrs.remove("missing_mount_local");
        o.parent = Some(a.parent);
        o.placement = local;
    }
    Ok(json!({}))
}

#[derive(Deserialize, JsonSchema)]
struct DetachArgs {
    ids: Vec<Id>,
}

fn detach(ctx: &mut Ctx, a: DetachArgs) -> CmdResult {
    ensure_exists(ctx.doc(), &a.ids)?;
    super::annotate::ensure_unlocked(ctx.doc(), &a.ids)?;
    let doc = ctx.doc_mut();
    for id in &a.ids {
        let attrs = &mut doc.objects.get_mut(id).unwrap().attrs;
        attrs.remove("missing_mount");
        attrs.remove("missing_mount_local");
        if doc.objects[id].parent.is_none() {
            continue;
        }
        let w = world(doc, *id).expect("exists");
        let layer = doc.objects[id].layer;
        let local = local_for_world(doc, &w, None, layer);
        let o = doc.objects.get_mut(id).expect("exists");
        o.parent = None;
        o.placement = local;
    }
    Ok(json!({}))
}

#[derive(Deserialize, JsonSchema)]
struct DuplicateArgs {
    ids: Vec<Id>,
    /// World-space offset for the copies, mm. Default none.
    #[serde(default)]
    offset: P3,
    /// Layer for the copies. Default: same as the originals.
    layer: Option<String>,
}

fn duplicate(ctx: &mut Ctx, a: DuplicateArgs) -> CmdResult {
    duplicate_with(ctx, a, Transform::Move)
}

fn duplicate_with(ctx: &mut Ctx, a: DuplicateArgs, mode: Transform) -> CmdResult {
    ensure_exists(ctx.doc(), &a.ids)?;
    let doc = ctx.doc();
    let layer = a.layer.as_deref().map(|l| layer_or_default(doc, Some(l))).transpose()?;
    let tops = top_level(doc, &a.ids);
    let mut map: HashMap<Id, Id> = HashMap::new();
    let mut copies = Vec::new();
    for &top in &tops {
        for id in doc.subtree(top) {
            let new_id = Uuid::new_v4();
            map.insert(id, new_id);
            let mut o = doc.objects[&id].clone();
            o.id = new_id;
            // A copy of a sketch-backed wall or floor is free geometry.
            o.sketch = None;
            if let Some(l) = layer {
                o.layer = l;
            }
            copies.push(o);
        }
    }
    for o in &mut copies {
        // Inside a copied subtree, point at the copied parent; tops keep the original's.
        if let Some(p) = o.parent
            && let Some(&np) = map.get(&p)
        {
            o.parent = Some(np);
        }
    }
    let new_tops: Vec<Id> = tops.iter().map(|t| map[t]).collect();
    let doc = ctx.doc_mut();
    for o in copies {
        doc.objects.insert(o.id, o);
    }
    let t = DAffine3::from_translation(DVec3::from_array(a.offset));
    transform_world(doc, &new_tops, mode, |w| t * w)?;
    doc.library.duplicate_instances(&map);
    for group in doc.variants.groups.values_mut() {
        let copies: Vec<_> = map.iter().filter_map(|(id, copy)| group.members.contains(id).then_some(*copy)).collect();
        group.members.extend(copies);
    }
    let pairs: HashMap<String, Id> = map.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    Ok(json!({ "ids": new_tops, "map": pairs }))
}

pub(super) fn repeat(ctx: &mut Ctx, id: Id, offset: P3) -> CmdResult {
    duplicate_with(ctx, DuplicateArgs { ids: vec![id], offset, layer: None }, Transform::Row)
}
pub(super) fn prune(ctx: &mut Ctx, ids: Vec<Id>) -> CmdResult {
    delete(ctx, DeleteArgs { ids, children: ChildPolicy::Delete, reserve_patch: false })
}
pub(super) fn shift(doc: &mut Document, id: Id, offset: P3) -> Result<(), CmdError> {
    let t = DAffine3::from_translation(DVec3::from_array(offset));
    transform_world(doc, &[id], Transform::Row, |w| t * w)
}

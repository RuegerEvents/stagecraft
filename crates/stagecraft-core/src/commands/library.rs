//! Reusable assemblies use the portable object clipboard format. Live instances
//! keep their previous defaults for a three-way merge when a revision is accepted.
use super::{clipboard, object};
use crate::{
    command::{CmdError, CmdResult, Kind, Registry},
    engine::Ctx,
    geom,
    model::{Id, Object, ObjectKind, P3},
};
use glam::DVec3;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Library {
    pub templates: imbl::OrdMap<String, Template>,
    pub instances: Vec<Instance>,
    pub rows: Vec<Row>,
}
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Layout {
    instances: Vec<Instance>,
    rows: Vec<Row>,
}
impl Layout {
    pub(super) fn share(&mut self, ids: &std::collections::BTreeSet<Id>) {
        self.instances.retain(|i| !i.ids.iter().any(|id| ids.contains(id)));
        for row in &mut self.rows {
            row.ids.retain(|id| !ids.contains(id));
        }
        self.rows.retain(|r| !r.ids.is_empty());
    }
}

impl Library {
    pub(super) fn snapshot(&self, members: &std::collections::BTreeSet<Id>) -> Layout {
        Layout {
            instances: self.instances.iter().filter(|i| i.ids.iter().any(|id| members.contains(id))).cloned().collect(),
            rows: self.rows.iter().filter(|r| r.ids.iter().any(|id| members.contains(id))).cloned().collect(),
        }
    }
    pub(super) fn swap_layout(&mut self, members: &std::collections::BTreeSet<Id>, incoming: Layout) -> Layout {
        let outgoing = self.snapshot(members);
        self.instances.retain(|i| !i.ids.iter().any(|id| members.contains(id)));
        self.rows.retain(|r| !r.ids.iter().any(|id| members.contains(id)));
        self.instances.extend(incoming.instances);
        self.rows.extend(incoming.rows);
        outgoing
    }

    /// Preserve links only for complete copies of an assembly.
    pub(super) fn duplicate_instances(&mut self, map: &std::collections::HashMap<Id, Id>) {
        let copies: Vec<_> = self
            .instances
            .iter()
            .filter_map(|instance| {
                let ids = instance.ids.iter().map(|old| map.get(old).copied()).collect::<Option<Vec<_>>>()?;
                Some(Instance { ids, ..instance.clone() })
            })
            .collect();
        self.instances.extend(copies);
    }

    /// An instance with a removed part can no longer be updated safely. The
    /// remaining objects keep their values and are ordinary editable objects.
    pub(super) fn remove_members(&mut self, sorted: &[Id]) {
        let survives = |id: &Id| sorted.binary_search(id).is_err();
        self.instances.retain(|i| i.ids.iter().all(survives));
        for row in &mut self.rows {
            row.ids.retain(survives);
        }
        self.rows.retain(|r| !r.ids.is_empty());
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Template {
    pub revision: u32,
    clip: Value,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub name: String,
    pub revision: u32,
    pub ids: Vec<Id>,
    base: Vec<Object>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub ids: Vec<Id>,
    pub spacing_mm: f64,
    #[serde(default)]
    pub angle_deg: f64,
    source: Option<String>,
}

fn row_step(spacing: f64, angle: f64) -> DVec3 {
    let (sin, cos) = angle.to_radians().sin_cos();
    DVec3::new(cos, sin, 0.) * spacing
}

impl Row {
    /// Actual minus nominal plan position, mm, with the first member as the reference.
    /// Differences in stage deck height do not count as a manual offset.
    pub fn offset_mm(&self, doc: &crate::Document, id: Id) -> Option<[f64; 2]> {
        let index = self.ids.iter().position(|key| *key == id)?;
        let origin = geom::world(doc, *self.ids.first()?)?.translation;
        let actual = geom::world(doc, id)?.translation;
        let delta = actual - origin - row_step(self.spacing_mm, self.angle_deg) * index as f64;
        Some([delta.x, delta.y])
    }
}

pub(super) fn register(r: &mut Registry) {
    r.add("assembly.save", Kind::Edit, "Save or revise a template from selected subtrees", save);
    r.add("assembly.place", Kind::Edit, "Place a linked assembly", place);
    r.add("assembly.preview", Kind::Query, "Preview changed defaults and retained local overrides", preview);
    r.add("assembly.update", Kind::Edit, "Accept a template revision and retain local overrides", update);
    r.add("assembly.export", Kind::Query, "Export a portable template clip including assets", export);
    r.add("assembly.import", Kind::Edit, "Import a portable template clip", import);
    r.add("row.create", Kind::Edit, "Repeat an object along a plan direction", create);
    r.add("row.preview", Kind::Query, "Preview row members to remove", row_preview);
    r.add("row.resize", Kind::Edit, "Change row length and spacing, retaining manual offsets", resize);
    r.add("mount.socket", Kind::Edit, "Save a model socket for future mounting", socket);
}

#[derive(Deserialize, JsonSchema)]
struct Save {
    /// Template name. Reuse to publish a revision.
    name: String,
    /// Roots of the assembly. Includes attached children.
    ids: Vec<Id>,
}
#[derive(Deserialize, JsonSchema)]
struct Name {
    name: String,
    /// Optional destination. Omit to receive the clip inline.
    path: Option<std::path::PathBuf>,
}
#[derive(Deserialize, JsonSchema)]
struct Import {
    name: String,
    /// Portable clip from assembly.export. Supply either clip or path.
    clip: Option<Value>,
    /// Path to a template file.
    path: Option<std::path::PathBuf>,
}
#[derive(Deserialize, JsonSchema)]
struct Place {
    name: String,
    /// World position of the first root, mm.
    at: P3,
    /// Target layer name or id, defaults to first layer.
    layer: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
struct Member {
    /// Id of any member.
    id: Id,
}

fn save(ctx: &mut Ctx, a: Save) -> CmdResult {
    let clip = clipboard::capture(ctx, a.ids)?;
    store(ctx, a.name, clip)
}
fn store(ctx: &mut Ctx, name: String, clip: Value) -> CmdResult {
    if name.trim().is_empty() {
        return Err(CmdError::invalid_args("empty template name"));
    }
    let revision = ctx.doc().library.templates.get(&name).map_or(1, |t| t.revision.saturating_add(1));
    ctx.doc_mut().library.templates.insert(name.clone(), Template { revision, clip });
    Ok(json!({"name":name,"revision":revision}))
}
fn template<'a>(ctx: &'a Ctx, name: &str) -> Result<&'a Template, CmdError> {
    ctx.doc().library.templates.get(name).ok_or_else(|| CmdError::not_found("template", name))
}
fn export(ctx: &mut Ctx, a: Name) -> CmdResult {
    let clip = &template(ctx, &a.name)?.clip;
    if let Some(path) = a.path {
        let bytes = serde_json::to_vec(clip).map_err(|e| CmdError::io(e.to_string()))?;
        crate::file::write_atomic(&path, &bytes)?;
        return Ok(json!({"path":path,"bytes":bytes.len()}));
    }
    Ok(clip.clone())
}
fn import(ctx: &mut Ctx, a: Import) -> CmdResult {
    // Validate using clipboard's structure and asset checks, keeping its imported dependencies.
    let input = match (a.clip, a.path) {
        (Some(clip), None) => clip,
        (None, Some(path)) => {
            let bytes = std::fs::read(&path).map_err(|e| CmdError::io(format!("{}: {e}", path.display())))?;
            serde_json::from_slice(&bytes).map_err(|e| CmdError::invalid_args(e.to_string()))?
        }
        _ => return Err(CmdError::invalid_args("supply either clip or path")),
    };
    let result = clipboard::insert(ctx, input, [0.; 3], None)?;
    let ids: Vec<Id> = decode(&result["ids"])?;
    let clip = clipboard::capture(ctx, ids)?;
    let map: BTreeMap<Id, Id> = decode(&result["map"])?;
    for id in map.values() {
        ctx.doc_mut().objects.remove(id);
    }
    store(ctx, a.name, clip)
}
fn decode<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T, CmdError> {
    serde_json::from_value(v.clone()).map_err(|e| CmdError::invalid_args(e.to_string()))
}
fn unpatch(o: &mut Object) {
    if let ObjectKind::Fixture { fid, cid, address, extra_addresses, .. } = &mut o.kind {
        *fid = None;
        *cid = None;
        *address = None;
        extra_addresses.clear();
    }
}
fn place(ctx: &mut Ctx, a: Place) -> CmdResult {
    let Template { revision, clip } = template(ctx, &a.name)?.clone();
    let origin: P3 = decode(&clip["tops"][0]["world"]["position"])?;
    let base: Vec<Object> = decode(&clip["objects"])?;
    let result = clipboard::insert(ctx, clip, (DVec3::from(a.at) - DVec3::from(origin)).to_array(), a.layer)?;
    let map: BTreeMap<Id, Id> = decode(&result["map"])?;
    let ids: Vec<_> = base.iter().map(|o| map[&o.id]).collect();
    let doc = ctx.doc_mut();
    for id in &ids {
        unpatch(doc.objects.get_mut(id).unwrap());
    }
    doc.library.instances.push(Instance { name: a.name, revision, ids, base });
    Ok(result)
}
// Only replace values still equal to the old template, descending into records
// so e.g. a custom stand height does not suppress new dimensions.
fn merge(old: &Value, new: &Value, live: &mut Value) {
    if live == old {
        *live = new.clone();
    } else if let (Some(old), Some(new), Some(live)) = (old.as_array(), new.as_array(), live.as_array_mut()) {
        if old.len() == new.len() && live.len() == new.len() {
            for ((before, after), value) in old.iter().zip(new).zip(live) {
                merge(before, after, value);
            }
        }
    } else if let (Some(old), Some(new), Some(live)) = (old.as_object(), new.as_object(), live.as_object_mut()) {
        for (key, value) in new {
            if let Some(prev) = old.get(key) {
                if let Some(current) = live.get_mut(key) {
                    merge(prev, value, current);
                }
            } else if !live.contains_key(key) {
                live.insert(key.clone(), value.clone());
            }
        }
        for (key, value) in old {
            if !new.contains_key(key) && live.get(key) == Some(value) {
                live.remove(key);
            }
        }
    }
}
fn preview(ctx: &mut Ctx, a: Member) -> CmdResult {
    revise(ctx, a.id, false)
}
fn update(ctx: &mut Ctx, a: Member) -> CmdResult {
    revise(ctx, a.id, true)
}
fn revise(ctx: &mut Ctx, id: Id, apply: bool) -> CmdResult {
    let index = ctx
        .doc()
        .library
        .instances
        .iter()
        .position(|i| i.ids.contains(&id))
        .ok_or_else(|| CmdError::not_found("instance", id))?;
    let mut instance = ctx.doc().library.instances[index].clone();
    let t = template(ctx, &instance.name)?;
    let revision = t.revision;
    let next: Vec<Object> = decode(&t.clip["objects"])?;
    if next.len() != instance.ids.len() || instance.base.len() != next.len() {
        return Err(CmdError::invalid_args("assembly structure changed; place a new instance"));
    }
    // Remap by source id when revising the same selection in a different order.
    let mut next = next;
    let by_id: BTreeMap<_, _> = next.iter().map(|o| (o.id, o)).collect();
    if instance.base.iter().all(|o| by_id.contains_key(&o.id)) {
        next = instance.base.iter().map(|o| by_id[&o.id].clone()).collect();
    }
    let parents = |objects: &[Object]| {
        let order: BTreeMap<_, _> = objects.iter().enumerate().map(|(i, o)| (o.id, i)).collect();
        objects.iter().map(|o| o.parent.and_then(|id| order.get(&id).copied())).collect::<Vec<_>>()
    };
    if parents(&next) != parents(&instance.base) {
        return Err(CmdError::invalid_args("assembly hierarchy changed; place a new instance"));
    }
    let mut changes = vec![];
    for ((old, new), id) in instance.base.iter().zip(&next).zip(&instance.ids) {
        if old.kind.type_name() != new.kind.type_name() {
            return Err(CmdError::invalid_args("assembly type changed; place a new instance"));
        }
        let live = super::object(ctx.doc(), *id)?;
        let mut updated = live.clone();
        if live.name == old.name {
            updated.name = new.name.clone();
        }
        if live.style == old.style {
            updated.style = new.style.clone();
        }
        let mut attrs = json!(live.attrs);
        merge(&json!(old.attrs), &json!(new.attrs), &mut attrs);
        updated.attrs = decode(&attrs)?;
        let mut kind = json!(live.kind);
        merge(&json!(old.kind), &json!(new.kind), &mut kind);
        // Patch is instance-specific even when the template also carries addresses.
        if matches!(live.kind, ObjectKind::Fixture { .. }) {
            let original = json!(live.kind);
            for k in ["address", "fid", "cid", "extra_addresses"] {
                if let Some(v) = original.get(k) {
                    kind[k] = v.clone();
                } else if let Some(m) = kind.as_object_mut() {
                    m.remove(k);
                }
            }
        }
        updated.kind = decode(&kind)?;
        // Array parameters live as one JSON attribute. Merge individual values so
        // a local tilt override does not prevent an updated cabinet configuration.
        if let (Some(before), Some(after), Some(current)) =
            (crate::array::spec(old), crate::array::spec(new), crate::array::spec(live))
        {
            let mut merged = json!(current);
            merge(&json!(before), &json!(after), &mut merged);
            let config: crate::array::Array = decode(&merged)?;
            if !config.valid() {
                return Err(CmdError::invalid_args("array overrides conflict with the new set configuration"));
            }
            updated.attrs.insert(crate::array::ATTR.into(), merged.to_string());
            updated.kind = super::array::kind(&config);
        }
        if old.parent.is_some() && live.placement == old.placement {
            updated.placement = new.placement;
        }
        if &updated != live {
            changes.push(updated);
        }
    }
    let report = json!({"name":instance.name,"from":instance.revision,"to":revision,"changes":changes});
    if apply {
        super::annotate::ensure_unlocked(ctx.doc(), &instance.ids)?;
        instance.base = next;
        instance.revision = revision;
        let doc = ctx.doc_mut();
        for o in changes {
            doc.objects.insert(o.id, o);
        }
        doc.library.instances[index] = instance;
    }
    Ok(report)
}

#[derive(Deserialize, JsonSchema)]
struct RowArgs {
    /// Existing member (seed for a new row).
    id: Id,
    /// Total number including the seed, 1..=1000.
    count: usize,
    /// Row direction in degrees counterclockwise from +X. Defaults to 0 for a new row or the current angle.
    angle_deg: Option<f64>,
    /// Centre spacing in mm, positive.
    spacing_mm: f64,
    /// Members to remove instead of trimming from the end.
    remove: Option<Vec<Id>>,
}
fn create(ctx: &mut Ctx, a: RowArgs) -> CmdResult {
    edit_row(ctx, a, true, true)
}
fn resize(ctx: &mut Ctx, a: RowArgs) -> CmdResult {
    edit_row(ctx, a, false, true)
}
fn row_preview(ctx: &mut Ctx, a: RowArgs) -> CmdResult {
    edit_row(ctx, a, false, false)
}
fn edit_row(ctx: &mut Ctx, a: RowArgs, new: bool, apply: bool) -> CmdResult {
    if !(1..=1000).contains(&a.count) || a.spacing_mm <= 0. {
        return Err(CmdError::invalid_args("use 1..1000 members and positive spacing"));
    }
    let doc = ctx.doc();
    let seed = super::object(doc, a.id)?;
    let index = doc.library.rows.iter().position(|row| row.ids.contains(&a.id));
    let mut row = match (index, new) {
        (None, true) => {
            Row { ids: vec![a.id], angle_deg: 0., spacing_mm: a.spacing_mm, source: seed.attrs.get("source").cloned() }
        }
        (Some(i), false) => doc.library.rows[i].clone(),
        _ => return Err(CmdError::invalid_args("expected a free seed for create or a row member for resize")),
    };
    super::ensure_exists(doc, &row.ids)?;
    let remove = a.remove.unwrap_or_else(|| row.ids.iter().skip(a.count).copied().collect());
    if remove.len() != row.ids.len().saturating_sub(a.count)
        || remove.iter().enumerate().any(|(i, id)| !row.ids.contains(id) || remove[..i].contains(id))
    {
        return Err(CmdError::invalid_args("remove must contain exactly the excess members"));
    }
    if !apply {
        return Ok(json!({"ids":row.ids,"remove":remove}));
    }
    super::annotate::ensure_unlocked(doc, &row.ids)?;
    if !remove.is_empty() {
        object::prune(ctx, remove.clone())?;
    }
    let angle = a.angle_deg.unwrap_or(row.angle_deg);
    let previous_step = row_step(row.spacing_mm, row.angle_deg);
    let next_step = row_step(a.spacing_mm, angle);
    let old = std::mem::take(&mut row.ids);
    for (i, id) in old.into_iter().enumerate() {
        if remove.contains(&id) {
            continue;
        }
        // Shift by the change of the nominal slot. Manual and deck-induced offsets survive.
        let delta = next_step * row.ids.len() as f64 - previous_step * i as f64;
        if delta.length_squared() > 1e-12 {
            object::shift(ctx.doc_mut(), id, delta.to_array())?;
            super::props::reseat(ctx.doc_mut(), id)?;
        }
        row.ids.push(id);
    }
    while row.ids.len() < a.count {
        let result = object::repeat(ctx, row.ids[0], (next_step * row.ids.len() as f64).to_array())?;
        let id: Id = decode(&result["ids"][0])?;
        let doc = ctx.doc_mut();
        super::props::reseat(doc, id)?;
        for child in doc.subtree(id) {
            unpatch(doc.objects.get_mut(&child).unwrap());
        }
        let attrs = &mut doc.objects.get_mut(&id).unwrap().attrs;
        if let Some(source) = &row.source {
            attrs.insert("source".into(), source.clone());
        } else {
            attrs.remove("source");
        }
        row.ids.push(id);
    }
    row.spacing_mm = a.spacing_mm;
    row.angle_deg = angle;
    let result = json!({"ids":row.ids,"remove":remove});
    let rows = &mut ctx.doc_mut().library.rows;
    if index.is_some() {
        let target = rows
            .iter_mut()
            .find(|r| r.ids.contains(&row.ids[0]))
            .ok_or_else(|| CmdError::invalid_args("row no longer exists"))?;
        *target = row;
    } else {
        rows.push(row);
    }
    Ok(result)
}
#[derive(Deserialize, JsonSchema)]
struct Socket {
    /// Object whose mounting point should be saved.
    id: Id,
    /// Local socket coordinates in mm, defaults to current parent mount.
    position: Option<P3>,
}
fn socket(ctx: &mut Ctx, a: Socket) -> CmdResult {
    let doc = ctx.doc();
    let o = super::object(doc, a.id)?;
    super::annotate::ensure_unlocked(doc, &[a.id])?;
    if !matches!(o.kind, ObjectKind::Model { .. }) || o.attrs.contains_key(crate::array::ATTR) {
        return Err(CmdError::invalid_args("socket calibration requires an ordinary model"));
    }
    let position = match a.position {
        Some(p) => p,
        None => {
            let p = o
                .parent
                .and_then(|id| crate::props::mount_point(doc, id))
                .ok_or_else(|| CmdError::invalid_args("attach to a stand or specify position"))?;
            geom::placement_to_affine(&o.placement).inverse().transform_point3(p.into()).to_array()
        }
    };
    ctx.doc_mut().objects.get_mut(&a.id).unwrap().attrs.insert("mount.socket".into(), json!(position).to_string());
    crate::props::remember_socket(ctx.doc_mut(), a.id, position);
    // Keep a calibrated socket on its host even if the model origin is offset.
    let doc = ctx.doc_mut();
    let local = crate::mounts::constrain(doc, a.id, doc.objects[&a.id].placement, false);
    doc.objects.get_mut(&a.id).unwrap().placement = local;
    Ok(json!({"position":position}))
}

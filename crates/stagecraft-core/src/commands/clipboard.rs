//! Copy and paste between documents: `object.copy` packs objects into a self-contained
//! clip (subtrees, world placement of each top, the tags, fixture types and assets they
//! use); `object.paste` puts a clip into the current document with fresh ids.

use std::collections::{HashMap, HashSet};

use glam::{DAffine3, DVec3};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{ensure_exists, layer_or_default, top_level};
use crate::asset::Asset;
use crate::command::{CmdError, CmdResult, Kind, Registry};
use crate::engine::Ctx;
use crate::fixture_type::FixtureType;
use crate::geom::{local_for_world, placement_to_affine, world_placement};
use crate::model::{Id, Object, ObjectKind, P3, Placement, Tag};
use crate::sheet::{base64_decode, base64_encode};

/// Version of the clip format, in the clip's `stagecraft_clip` field.
pub const CLIP_FORMAT: u32 = 1;

pub(super) fn register(r: &mut Registry) {
    r.add(
        "object.copy",
        Kind::Query,
        "Pack objects with everything attached to them into a clip for object.paste (any document)",
        copy,
    );
    r.add("object.paste", Kind::Edit, "Insert a clip from object.copy with new ids", paste);
}

/// The clip: everything needed to rebuild the objects in another document.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Clip {
    /// Format marker, [`CLIP_FORMAT`].
    stagecraft_clip: u32,
    /// The copied objects without a copied ancestor, with their world placement.
    tops: Vec<ClipTop>,
    /// Every copied object (tops and their subtrees), parents before children. Ids,
    /// layers and tags are the source document's.
    objects: Vec<Object>,
    /// Tags the objects use.
    #[serde(default)]
    tags: Vec<Tag>,
    /// Fixture types the fixtures use.
    #[serde(default)]
    fixture_types: Vec<FixtureType>,
    /// Files the fixture types, models and underlays use.
    #[serde(default)]
    assets: Vec<ClipAsset>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipTop {
    id: Id,
    /// World placement in the source document, mm and degrees.
    world: Placement,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipAsset {
    /// SHA-256 of the bytes, lowercase hex.
    hash: String,
    file_name: String,
    ext: String,
    /// The bytes, base64.
    data: String,
}

/// Asset hashes an object refers to directly.
pub(super) fn object_assets(o: &Object) -> Vec<String> {
    match &o.kind {
        ObjectKind::Model { parts, .. } => parts.iter().map(|p| p.asset.clone()).collect(),
        ObjectKind::Underlay { source, raster, linework, .. } => {
            std::iter::once(source.clone()).chain(raster.clone()).chain(linework.clone()).collect()
        }
        _ => Vec::new(),
    }
}

fn fixture_type_key(o: &Object) -> Option<&str> {
    match &o.kind {
        ObjectKind::Fixture { gdtf, .. } => gdtf.as_deref(),
        _ => None,
    }
}

#[derive(Deserialize, JsonSchema)]
struct CopyArgs {
    /// Objects to copy. Everything attached to them comes along.
    ids: Vec<Id>,
}

fn copy(ctx: &mut Ctx, a: CopyArgs) -> CmdResult {
    if a.ids.is_empty() {
        return Err(CmdError::invalid_args("nothing to copy: ids is empty"));
    }
    let doc = ctx.doc();
    ensure_exists(doc, &a.ids)?;
    let tops = top_level(doc, &a.ids);
    let mut objects = Vec::new();
    let mut tag_ids: Vec<Id> = Vec::new();
    let mut type_keys: Vec<String> = Vec::new();
    let mut hashes: Vec<String> = Vec::new();
    let push = |v: &mut Vec<String>, s: String| {
        if !v.contains(&s) {
            v.push(s);
        }
    };
    for &top in &tops {
        for id in doc.subtree(top) {
            let mut o = doc.objects[&id].clone();
            // Copying a suspended item alone intentionally drops its host.
            // Retain a diagnostic, but never let a later variant switch silently
            // reattach a pasted copy to the original parent.
            if id == top {
                o.attrs.remove("missing_mount_local");
                if let Some(parent) = o.parent
                    && matches!(
                        crate::mounts::constraint(doc, id),
                        Some(crate::mounts::Constraint::Rail { .. } | crate::mounts::Constraint::Fixed)
                    )
                {
                    o.attrs.insert("missing_mount".into(), parent.to_string());
                }
            }
            // Copies are free geometry, as with object.duplicate.
            o.sketch = None;
            for t in &o.tags {
                if !tag_ids.contains(t) {
                    tag_ids.push(*t);
                }
            }
            if let Some(k) = fixture_type_key(&o)
                && doc.fixture_types.contains_key(k)
            {
                push(&mut type_keys, k.to_owned());
            }
            for h in object_assets(&o) {
                push(&mut hashes, h);
            }
            objects.push(o);
        }
    }
    let fixture_types: Vec<FixtureType> = type_keys.iter().map(|k| doc.fixture_types[k].clone()).collect();
    for t in &fixture_types {
        push(&mut hashes, t.asset.clone());
    }
    let assets = hashes
        .iter()
        .filter_map(|h| doc.assets.get(h))
        .map(|a| ClipAsset {
            hash: a.hash.clone(),
            file_name: a.file_name.clone(),
            ext: a.ext.clone(),
            data: base64_encode(a.data.as_slice()),
        })
        .collect();
    let clip = Clip {
        stagecraft_clip: CLIP_FORMAT,
        tops: tops.iter().map(|&id| ClipTop { id, world: world_placement(doc, id).expect("exists") }).collect(),
        objects,
        tags: tag_ids.iter().filter_map(|t| doc.tags.get(t).cloned()).collect(),
        fixture_types,
        assets,
    };
    serde_json::to_value(clip).map_err(|e| CmdError::new("internal", e.to_string()))
}

#[derive(Deserialize, JsonSchema)]
struct PasteArgs {
    /// A clip as returned by `object.copy` (from this or another document).
    clip: Value,
    /// World-space offset added to the copied position, mm. Default none (the objects
    /// land where they were in the source document).
    #[serde(default)]
    offset: P3,
    /// Layer id or name for the pasted objects. Default: the first layer.
    layer: Option<String>,
}

fn bad(msg: impl Into<String>) -> CmdError {
    CmdError::invalid_args(format!("not a StageCraft clip: {}", msg.into()))
}

fn paste(ctx: &mut Ctx, a: PasteArgs) -> CmdResult {
    let format = a.clip.get("stagecraft_clip").and_then(Value::as_u64);
    match format {
        Some(f) if f == CLIP_FORMAT as u64 => {}
        Some(f) => return Err(bad(format!("format {f}, this version reads {CLIP_FORMAT}"))),
        None => return Err(bad("the `stagecraft_clip` marker is missing")),
    }
    let clip: Clip = serde_json::from_value(a.clip).map_err(|e| bad(e.to_string()))?;
    let doc = ctx.doc();
    let layer = layer_or_default(doc, a.layer.as_deref())?;

    // Structure: unique ids, tops among the objects, every other object hangs on an
    // object of the clip, and all of them are reachable from a top (no loops).
    let mut by_id: HashMap<Id, &Object> = HashMap::new();
    for o in &clip.objects {
        if by_id.insert(o.id, o).is_some() {
            return Err(bad(format!("object {} appears twice", o.id)));
        }
    }
    if clip.tops.is_empty() {
        return Err(bad("no objects"));
    }
    let top_ids: HashSet<Id> = clip.tops.iter().map(|t| t.id).collect();
    if top_ids.len() != clip.tops.len() {
        return Err(bad("a top appears twice"));
    }
    for t in &clip.tops {
        if !by_id.contains_key(&t.id) {
            return Err(bad(format!("top {} is not among the objects", t.id)));
        }
    }
    let mut children: HashMap<Id, Vec<Id>> = HashMap::new();
    for o in &clip.objects {
        if top_ids.contains(&o.id) {
            continue;
        }
        match o.parent {
            Some(p) if by_id.contains_key(&p) => children.entry(p).or_default().push(o.id),
            _ => return Err(bad(format!("object {} is neither a top nor attached to a copied object", o.id))),
        }
    }
    let mut order: Vec<Id> = clip.tops.iter().map(|t| t.id).collect();
    let mut i = 0;
    while i < order.len() {
        if let Some(k) = children.get(&order[i]) {
            order.extend(k.iter().copied());
        }
        i += 1;
    }
    if order.len() != clip.objects.len() {
        return Err(bad("objects are attached in a loop"));
    }

    // Assets: decode and check the hash; the ones the document lacks get added.
    let mut new_assets: Vec<Asset> = Vec::new();
    let mut available: HashSet<String> = doc.assets.keys().cloned().collect();
    for ca in &clip.assets {
        if doc.assets.contains_key(&ca.hash) || new_assets.iter().any(|x| x.hash == ca.hash) {
            continue;
        }
        let data = base64_decode(&ca.data).ok_or_else(|| bad(format!("asset {} is not valid base64", ca.hash)))?;
        let asset = Asset::new(&ca.file_name, &ca.ext, data);
        if asset.hash != ca.hash {
            return Err(bad(format!("asset {} does not match its SHA-256 ({})", ca.hash, asset.hash)));
        }
        available.insert(asset.hash.clone());
        new_assets.push(asset);
    }
    let missing = |h: &str| -> Result<(), CmdError> {
        if available.contains(h) { Ok(()) } else { Err(bad(format!("asset {h} is neither in the clip nor here"))) }
    };
    // Fixture types: keep the document's own of the same key.
    let mut new_types: Vec<FixtureType> = Vec::new();
    for t in &clip.fixture_types {
        if doc.fixture_types.contains_key(&t.key) || new_types.iter().any(|x| x.key == t.key) {
            continue;
        }
        missing(&t.asset)?;
        new_types.push(t.clone());
    }
    for o in &clip.objects {
        for h in object_assets(o) {
            missing(&h)?;
        }
    }
    let clip_tags: HashMap<Id, &Tag> = clip.tags.iter().map(|t| (t.id, t)).collect();

    // Fresh ids for every object.
    let map: HashMap<Id, Id> = order.iter().map(|&id| (id, Uuid::new_v4())).collect();
    let offset = DAffine3::from_translation(DVec3::from_array(a.offset));
    let doc = ctx.doc_mut();
    for asset in new_assets {
        doc.assets.insert(asset.hash.clone(), asset);
    }
    for t in new_types {
        doc.fixture_types.insert(t.key.clone(), t);
    }
    // Tags by name: reuse the document's, create the rest. Unknown tag ids are dropped.
    let mut tag_map: HashMap<Id, Id> = HashMap::new();
    for (old, t) in &clip_tags {
        let name = t.name.trim();
        if name.is_empty() {
            continue;
        }
        let id = match doc.tags.values().find(|x| x.name == name) {
            Some(x) => x.id,
            None => {
                let id = Uuid::new_v4();
                doc.tags.insert(id, Tag { id, name: name.to_owned(), color: t.color.clone() });
                id
            }
        };
        tag_map.insert(*old, id);
    }
    // Parents before children, so a child's placement (relative to its parent) needs
    // nothing more; tops are placed at their world placement plus the offset.
    let worlds: HashMap<Id, Placement> = clip.tops.iter().map(|t| (t.id, t.world)).collect();
    for old in &order {
        let mut o = by_id[old].clone();
        o.id = map[old];
        o.layer = layer;
        o.sketch = None;
        let mut tags: Vec<Id> = o.tags.iter().filter_map(|t| tag_map.get(t).copied()).collect();
        tags.sort();
        tags.dedup();
        o.tags = tags;
        if let Some(w) = worlds.get(old) {
            o.parent = None;
            let target = offset * placement_to_affine(w);
            o.placement = local_for_world(doc, &target, None, layer);
        } else {
            o.parent = o.parent.map(|p| map[&p]);
        }
        doc.objects.insert(o.id, o);
    }
    let new_tops: Vec<Id> = clip.tops.iter().map(|t| map[&t.id]).collect();
    let pairs: HashMap<String, Id> = map.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    Ok(json!({ "ids": new_tops, "map": pairs }))
}

pub(super) fn capture(ctx: &mut Ctx, ids: Vec<Id>) -> CmdResult {
    copy(ctx, CopyArgs { ids })
}
pub(super) fn insert(ctx: &mut Ctx, clip: Value, offset: P3, layer: Option<String>) -> CmdResult {
    paste(ctx, PasteArgs { clip, offset, layer })
}

//! Swap just the objects owned by an option group, preserving identity across alternatives.
use crate::{
    command::{CmdError, CmdResult, Kind, Registry},
    engine::Ctx,
    geom,
    model::{Document, Id, ObjectKind, VariantGroup},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn register(r: &mut Registry) {
    r.add("variant.delete", Kind::Edit, "Remove an option or dissolve a group into the shared scene", delete);
    r.add("variant.rename", Kind::Edit, "Rename a group, option or combination and update references", rename);
    r.add("variant.update", Kind::Edit, "Change a saved choice and activate that combination", update);
    r.add("variant.forget", Kind::Edit, "Delete a saved combination without changing the scene", forget);
    r.add("variant.create", Kind::Edit, "Create a group from selected trees and edit a copy", create);
    r.add("variant.assign", Kind::Edit, "Assign new objects to the active option or share them", assign);
    r.add("variant.duplicate", Kind::Edit, "Duplicate the active alternative and edit the copy", duplicate);
    r.add("variant.switch", Kind::Edit, "Activate an alternative", switch);
    r.add("variant.save", Kind::Edit, "Save or update a named combination", save);
    r.add("variant.apply", Kind::Edit, "Activate a saved combination", apply);
    r.add("variant.list", Kind::Query, "List alternatives and saved combinations", list);
}
#[derive(Deserialize, JsonSchema)]
struct Create {
    group: String,
    /// Selected objects. Includes their descendants, linked assemblies and complete rows.
    #[serde(default)]
    ids: Vec<Id>,
    /// First option name, default A.
    original: Option<String>,
    /// Copy name, default B.
    name: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
struct Assign {
    /// Empty string makes these objects shared across all alternatives.
    group: String,
    ids: Vec<Id>,
}
#[derive(Deserialize, JsonSchema)]
struct Choice {
    group: String,
    name: String,
}
#[derive(Deserialize, JsonSchema)]
struct Named {
    name: String,
}
#[derive(Deserialize, JsonSchema)]
struct Empty {}
fn valid(name: &str) -> Result<(), CmdError> {
    if name.trim().is_empty() {
        return Err(CmdError::invalid_args("expected a non-empty name"));
    }
    Ok(())
}
pub(super) fn owner(doc: &Document, id: Id) -> Option<&str> {
    doc.variants.groups.iter().find(|(_, g)| g.members.contains(&id)).map(|(name, _)| name.as_str())
}

fn trees(doc: &Document, ids: &[Id]) -> Result<BTreeSet<Id>, CmdError> {
    if ids.is_empty() {
        return Err(CmdError::invalid_args("select objects first"));
    }
    // Build a star per editable unit so a large row takes linear stack space.
    let mut links = BTreeMap::<Id, Vec<Id>>::new();
    for related in doc.library.rows.iter().map(|r| &r.ids).chain(doc.library.instances.iter().map(|i| &i.ids)) {
        if let Some((&root, rest)) = related.split_first() {
            links.entry(root).or_default().extend(rest);
            for &id in rest {
                links.entry(id).or_default().push(root);
            }
        }
    }
    let mut set = BTreeSet::new();
    for &id in ids {
        super::object(doc, id)?;
        let group = owner(doc, id);
        let mut stack = vec![id];
        while let Some(node) = stack.pop() {
            if !set.insert(node) {
                continue;
            }
            super::object(doc, node)?;
            if let Some(related) = links.remove(&node) {
                stack.extend(related);
            }
            // Independently managed branches keep their own group.
            stack.extend(
                doc.children(node)
                    .into_iter()
                    .filter(|child| owner(doc, *child).is_none_or(|name| Some(name) == group)),
            );
        }
    }
    if set.iter().any(|id| doc.objects[id].sketch.is_some()) {
        return Err(CmdError::invalid("sketch geometry must remain shared"));
    }
    Ok(set)
}
fn create(ctx: &mut Ctx, a: Create) -> CmdResult {
    valid(&a.group)?;
    let original = a.original.unwrap_or_else(|| "A".into());
    valid(&original)?;
    let members = if a.ids.is_empty() { BTreeSet::new() } else { trees(ctx.doc(), &a.ids)? };
    let groups = &ctx.doc().variants.groups;
    if groups.contains_key(&a.group) || groups.values().any(|g| !g.members.is_disjoint(&members)) {
        return Err(CmdError::invalid("group already exists or selection already belongs to a group"));
    }
    let mut g = VariantGroup { active: original.clone(), members, ..Default::default() };
    // Older combinations must keep showing the scene as it was before this split.
    for choices in ctx.doc_mut().variants.combinations.values_mut() {
        choices.insert(a.group.clone(), original.clone());
    }
    g.options.insert(original, Default::default());
    ctx.doc_mut().variants.groups.insert(a.group.clone(), g);
    duplicate(ctx, Choice { group: a.group, name: a.name.unwrap_or_else(|| "B".into()) })
}
fn assign(ctx: &mut Ctx, a: Assign) -> CmdResult {
    let members = trees(ctx.doc(), &a.ids)?;
    let groups = &mut ctx.doc_mut().variants.groups;
    if !a.group.is_empty() && !groups.contains_key(&a.group) {
        return Err(CmdError::not_found("group", &a.group));
    }
    // Move the visible version. Remove old group snapshots, including patch
    // reservations, so switching the old group can never resurrect a duplicate.
    for (name, g) in groups.iter_mut() {
        if name == &a.group || g.members.is_disjoint(&members) {
            continue;
        }
        g.members.retain(|i| !members.contains(i));
        for layout in g.layouts.values_mut() {
            layout.share(&members);
        }
        for mounts in g.fallback.values_mut() {
            for i in &members {
                mounts.remove(i);
            }
        }
        for objects in g.options.values_mut().chain(g.reserved.values_mut()) {
            for i in &members {
                objects.remove(i);
            }
        }
    }
    if let Some(g) = groups.get_mut(&a.group) {
        g.members.extend(members);
    }
    Ok(json!({}))
}
fn duplicate(ctx: &mut Ctx, a: Choice) -> CmdResult {
    let before = ctx.doc().clone();
    valid(&a.name)?;
    let doc = ctx.doc_mut();
    let g = doc.variants.groups.get_mut(&a.group).ok_or_else(|| CmdError::not_found("group", &a.group))?;
    if g.options.contains_key(&a.name) {
        return Err(CmdError::invalid("alternative already exists"));
    }
    g.fallback.insert(g.active.clone(), mount_positions(&before, &g.members));
    g.layouts.insert(g.active.clone(), doc.library.snapshot(&g.members));
    let snapshot = g.members.iter().filter_map(|i| doc.objects.get(i).map(|o| (*i, o.clone()))).collect();
    g.options.insert(g.active.clone(), snapshot);
    g.options.insert(a.name.clone(), Default::default());
    if let Some(reserved) = g.reserved.get(&g.active).cloned() {
        g.reserved.insert(a.name.clone(), reserved);
    }
    g.active = a.name;
    Ok(json!({}))
}
fn switch(ctx: &mut Ctx, a: Choice) -> CmdResult {
    activate(ctx.doc_mut(), BTreeMap::from([(a.group, a.name)]))
}
fn save(ctx: &mut Ctx, a: Named) -> CmdResult {
    valid(&a.name)?;
    let v = &mut ctx.doc_mut().variants;
    if v.groups.is_empty() {
        return Err(CmdError::invalid("create a variant group first"));
    }
    v.combinations.insert(a.name, v.groups.iter().map(|(k, g)| (k.clone(), g.active.clone())).collect());
    Ok(json!({}))
}
fn apply(ctx: &mut Ctx, a: Named) -> CmdResult {
    let choices = ctx
        .doc()
        .variants
        .combinations
        .get(&a.name)
        .ok_or_else(|| CmdError::not_found("combination", &a.name))?
        .clone();
    activate(ctx.doc_mut(), choices)
}
fn list(ctx: &mut Ctx, _: Empty) -> CmdResult {
    let v = &ctx.doc().variants;
    let groups: Vec<_> = v
        .groups
        .iter()
        .map(|(name, g)| {
            let options: Vec<_> = g.options.keys().collect();
            json!({"group":name,"active":g.active,"options":options,"members":g.members})
        })
        .collect();
    Ok(json!({"groups":groups,"combinations":v.combinations}))
}
fn activate(doc: &mut Document, choices: BTreeMap<String, String>) -> CmdResult {
    let before = doc.clone();
    let mut restored = BTreeSet::new();
    for (key, name) in choices {
        let g = doc.variants.groups.get_mut(&key).ok_or_else(|| CmdError::not_found("group", &key))?;
        if g.active == name {
            continue;
        }
        for id in &g.members {
            if let Some(o) = doc.objects.get(id) {
                sync_patch(o, g.options.values_mut().chain(g.reserved.values_mut()));
            }
        }
        let incoming =
            std::mem::take(g.options.get_mut(&name).ok_or_else(|| CmdError::not_found("alternative", &name))?);
        g.fallback.insert(g.active.clone(), mount_positions(&before, &g.members));
        let incoming_layout = g.layouts.remove(&name).unwrap_or_default();
        let outgoing_layout = doc.library.swap_layout(&g.members, incoming_layout);
        g.layouts.insert(g.active.clone(), outgoing_layout);
        let mut outgoing = imbl::OrdMap::new();
        for id in std::mem::take(&mut g.members) {
            if let Some(o) = doc.objects.remove(&id) {
                outgoing.insert(id, o);
            }
        }
        g.options.insert(std::mem::replace(&mut g.active, name), outgoing);
        for (id, o) in incoming {
            if id != o.id || !doc.layers.contains_key(&o.layer) || doc.objects.contains_key(&id) {
                return Err(CmdError::invalid("invalid alternative or missing layer"));
            }
            restored.insert(id);
            g.members.insert(id);
            doc.objects.insert(id, o);
        }
    }
    let mut missing = Vec::new();
    for (&id, o) in doc.objects.clone().iter() {
        if let Some(parent) = o.parent
            && !doc.objects.contains_key(&parent)
        {
            let world = restored
                .contains(&id)
                .then(|| doc.variants.groups.values().find_map(|g| g.fallback.get(&g.active)?.get(&id)))
                .flatten()
                .map(geom::placement_to_affine)
                .or_else(|| geom::world(&before, id))
                .or_else(|| geom::world(doc, id))
                .ok_or_else(|| CmdError::invalid("invalid attachment"))?;
            let placement = geom::local_for_world(doc, &world, None, o.layer);
            let obj = doc.objects.get_mut(&id).unwrap();
            obj.attrs.insert("missing_mount_local".into(), serde_json::to_string(&obj.placement).unwrap());
            obj.parent = None;
            obj.placement = placement;
            obj.attrs.insert("missing_mount".into(), parent.to_string());
            missing.push(id);
        } else if o.parent.is_none()
            && let Some(parent) = o.attrs.get("missing_mount").and_then(|v| v.parse::<Id>().ok())
        {
            if doc.objects.contains_key(&parent)
                && let Some(local) = o.attrs.get("missing_mount_local").and_then(|v| serde_json::from_str(v).ok())
            {
                let obj = doc.objects.get_mut(&id).unwrap();
                obj.parent = Some(parent);
                obj.placement = local;
                obj.attrs.remove("missing_mount");
                obj.attrs.remove("missing_mount_local");
                restored.insert(id);
            } else {
                missing.push(id);
            }
        }
    }
    for id in restored {
        if geom::world(doc, id).is_none() {
            return Err(CmdError::invalid("attachment cycle"));
        }
    }
    let mut fids = BTreeMap::new();
    let mut duplicate_fids = BTreeSet::new();
    for o in doc.objects.values() {
        if let ObjectKind::Fixture { fid: Some(fid), .. } = o.kind
            && let Some(previous) = fids.insert(fid, o.id)
        {
            duplicate_fids.insert(previous);
            duplicate_fids.insert(o.id);
        }
    }
    Ok(
        json!({"missing_mounts":missing,"duplicate_fids":duplicate_fids,"patch_conflicts":crate::patch::conflicting(doc)}),
    )
}

// Propagate device identity and patch without overwriting local placement.
fn sync_patch<'a>(o: &crate::Object, snapshots: impl Iterator<Item = &'a mut imbl::OrdMap<Id, crate::Object>>) {
    if let ObjectKind::Fixture { address, ref extra_addresses, fid, ref cid, .. } = o.kind {
        for snapshot in snapshots {
            if let Some(other) = snapshot.get_mut(&o.id)
                && let ObjectKind::Fixture { address: a, extra_addresses: b, fid: f, cid: c, .. } = &mut other.kind
            {
                *a = address;
                b.clone_from(extra_addresses);
                *f = fid;
                c.clone_from(cid);
            }
        }
    }
}

pub(super) fn remove(doc: &mut Document, id: Id, reserve: bool) {
    for g in doc.variants.groups.values_mut() {
        if g.members.remove(&id) {
            let o = &doc.objects[&id];
            sync_patch(o, g.options.values_mut().chain(g.reserved.values_mut()));
            if reserve && matches!(o.kind, ObjectKind::Fixture { .. }) {
                g.reserved.entry(g.active.clone()).or_default().insert(id, o.clone());
            }
        }
    }
}

fn mount_positions(doc: &Document, members: &BTreeSet<Id>) -> imbl::OrdMap<Id, crate::Placement> {
    members
        .iter()
        .filter_map(|id| {
            // The parent can move into another group while this option is hidden.
            doc.objects.get(id)?.parent?;
            Some((*id, geom::world_placement(doc, *id)?))
        })
        .collect()
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Target {
    Group,
    Option,
    Combination,
}

#[derive(Deserialize, JsonSchema)]
struct Rename {
    target: Target,
    /// Parent group for option names.
    group: Option<String>,
    name: String,
    new_name: String,
}
fn rename_key<T>(map: &mut BTreeMap<String, T>, old: &str, new: &str) {
    if let Some(value) = map.remove(old) {
        map.insert(new.to_owned(), value);
    }
}
fn rename(ctx: &mut Ctx, a: Rename) -> CmdResult {
    let old = a.name.as_str();
    let new = a.new_name.trim();
    valid(new)?;
    let v = &mut ctx.doc_mut().variants;
    let check = |exists: bool, taken: bool| {
        if !exists {
            Err(CmdError::invalid_args("unknown variant name"))
        } else if old != new && taken {
            Err(CmdError::invalid_args("name already in use"))
        } else {
            Ok(())
        }
    };
    match a.target {
        Target::Group => {
            check(v.groups.contains_key(old), v.groups.contains_key(new))?;
            rename_key(&mut v.groups, old, new);
            for choices in v.combinations.values_mut() {
                rename_key(choices, old, new);
            }
        }
        Target::Combination => {
            check(v.combinations.contains_key(old), v.combinations.contains_key(new))?;
            rename_key(&mut v.combinations, old, new);
            relink_sheets(ctx.doc_mut(), old, Some(new));
        }
        Target::Option => {
            let group = a.group.as_deref().ok_or_else(|| CmdError::invalid_args("missing group"))?;
            let g = v.groups.get_mut(group).ok_or_else(|| CmdError::not_found("group", group))?;
            check(g.options.contains_key(old), g.options.contains_key(new))?;
            rename_key(&mut g.options, old, new);
            rename_key(&mut g.layouts, old, new);
            rename_key(&mut g.reserved, old, new);
            rename_key(&mut g.fallback, old, new);
            if g.active == old {
                g.active = new.into();
            }
            for choices in v.combinations.values_mut() {
                if let Some(value) = choices.get_mut(group)
                    && value == old
                {
                    *value = new.into();
                }
            }
        }
    }
    Ok(json!({"name":new}))
}

#[derive(Deserialize, JsonSchema)]
struct Update {
    /// Saved combination to edit and preview.
    name: String,
    group: String,
    /// Option to save for this group.
    option: String,
}
fn update(ctx: &mut Ctx, a: Update) -> CmdResult {
    let doc = ctx.doc_mut();
    let choices =
        doc.variants.combinations.get_mut(&a.name).ok_or_else(|| CmdError::not_found("combination", &a.name))?;
    choices.insert(a.group, a.option);
    let choices = choices.clone();
    activate(doc, choices)
}
fn relink_sheets(doc: &mut Document, old: &str, new: Option<&str>) {
    let ids: Vec<_> = doc.sheets.values().filter(|s| s.combination.as_deref() == Some(old)).map(|s| s.id).collect();
    for id in ids {
        doc.sheets.get_mut(&id).expect("listed").combination = new.map(str::to_owned);
    }
}

fn forget(ctx: &mut Ctx, a: Named) -> CmdResult {
    ctx.doc_mut().variants.combinations.remove(&a.name).ok_or_else(|| CmdError::not_found("combination", &a.name))?;
    relink_sheets(ctx.doc_mut(), &a.name, None);
    Ok(json!({}))
}

impl Document {
    /// Resolve a set of design choices for output without editing the live document.
    pub fn with_variants(&self, choices: BTreeMap<String, String>) -> Result<Self, CmdError> {
        let mut copy = self.clone();
        activate(&mut copy, choices)?;
        Ok(copy)
    }
}

#[derive(Deserialize, JsonSchema)]
struct Delete {
    group: String,
    /// Omit to dissolve the group and keep its active objects shared.
    name: Option<String>,
    /// Surviving option for affected combinations and the live scene. Defaults to
    /// the current option if retained, otherwise the first surviving option.
    fallback: Option<String>,
}
fn delete(ctx: &mut Ctx, a: Delete) -> CmdResult {
    let doc = ctx.doc_mut();
    let g = doc.variants.groups.get(&a.group).ok_or_else(|| CmdError::not_found("group", &a.group))?;
    let Some(name) = a.name else {
        if a.fallback.is_some() {
            return Err(CmdError::invalid_args("fallback requires an option name"));
        }
        doc.variants.groups.remove(&a.group);
        let mut empty = Vec::new();
        for (key, choices) in &mut doc.variants.combinations {
            if choices.remove(&a.group).is_some() && choices.is_empty() {
                empty.push(key.clone());
            }
        }
        for key in &empty {
            forget(ctx, Named { name: key.clone() })?;
        }
        return Ok(json!({"shared":true,"removed_combinations":empty}));
    };
    if !g.options.contains_key(&name) {
        return Err(CmdError::not_found("alternative", &name));
    }
    let next = g
        .options
        .keys()
        .find(|candidate| *candidate != &name)
        .ok_or_else(|| CmdError::invalid("cannot delete the last alternative; dissolve the group instead"))?;
    let active = g.active == name;
    let fallback = a.fallback.unwrap_or_else(|| if active { next.clone() } else { g.active.clone() });
    if fallback == name || !g.options.contains_key(&fallback) {
        return Err(CmdError::invalid_args("fallback must be a surviving alternative"));
    }
    let mut result =
        if active { activate(doc, BTreeMap::from([(a.group.clone(), fallback.clone())]))? } else { json!({}) };
    let g = doc.variants.groups.get_mut(&a.group).expect("checked");
    g.options.remove(&name);
    g.reserved.remove(&name);
    g.layouts.remove(&name);
    g.fallback.remove(&name);
    for choices in doc.variants.combinations.values_mut() {
        if let Some(value) = choices.get_mut(&a.group)
            && *value == name
        {
            value.clone_from(&fallback);
        }
    }
    result["fallback"] = json!(fallback);
    Ok(result)
}
